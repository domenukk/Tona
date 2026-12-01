#[cfg(feature = "simd")]
use wide::f32x8;

/// Distance to the target below which the smoother snaps onto it (-120 dB), so a
/// ramp to zero (e.g. a mute) ends in exact 0.0 instead of approaching it forever.
pub const SNAP_EPSILON: f32 = 1e-6;
/// Magnitude below which the current value is flushed to zero to avoid denormals.
const DENORMAL_FLOOR: f32 = 1e-30;
/// Default smoothing time constant (5 ms).
const DEFAULT_TIME_CONSTANT_SECS: f32 = 0.005;
/// Minimum clamped smoothing time constant (1 us).
const MIN_TIME_CONSTANT_SECS: f32 = 1e-6;
/// Default fallback sample rate in `f32` when given a non-finite or non-positive rate (44.1 kHz).
const DEFAULT_SMOOTHER_SAMPLE_RATE_F32: f32 = 44_100.0;
/// Minimum clamped sample rate in Hz avoiding division by zero.
const MIN_SMOOTHER_SAMPLE_RATE_F32: f32 = 1.0;

/// Helper for smoothing parameter changes.
#[derive(Debug, Clone)]
pub struct ParameterSmoother {
    pub current: f32,
    pub target: f32,
    pub alpha: f32, // (1.0 - alpha) * current + alpha * target
    pub beta_pow: [f32; 8],
}

impl Default for ParameterSmoother {
    fn default() -> Self {
        Self::new_with_time_constant_f32(
            0.0,
            DEFAULT_TIME_CONSTANT_SECS,
            DEFAULT_SMOOTHER_SAMPLE_RATE_F32,
        )
    }
}

impl ParameterSmoother {
    /// Computes one-pole `alpha` from a time constant (seconds) and `f32` sample rate (Hz)
    /// with zero `f64` conversions or Cortex-M33 soft-float calls.
    #[inline]
    #[must_use]
    pub fn alpha_from_time_constant_f32(time_constant_s: f32, sample_rate_hz: f32) -> f32 {
        let tc = if time_constant_s.is_finite() {
            time_constant_s.max(MIN_TIME_CONSTANT_SECS)
        } else {
            DEFAULT_TIME_CONSTANT_SECS
        };
        let sr = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
            sample_rate_hz.max(MIN_SMOOTHER_SAMPLE_RATE_F32)
        } else {
            DEFAULT_SMOOTHER_SAMPLE_RATE_F32
        };
        (1.0 - libm::expf(-1.0 / (tc * sr))).clamp(0.0, 1.0)
    }

    /// Computes alpha from a time constant (in seconds) and `f64` sample rate (`0` soft-float).
    fn compute_alpha(time_constant_s: f32, sample_rate: f64) -> f32 {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        Self::alpha_from_time_constant_f32(time_constant_s, sr)
    }

    /// Precomputes the powers-of-beta table used by SIMD processing.
    fn compute_beta_pow(alpha: f32) -> [f32; 8] {
        let beta = 1.0 - alpha;
        let mut beta_pow = [0.0; 8];
        let mut p = 1.0;
        for x in &mut beta_pow {
            p *= beta;
            *x = p;
        }
        beta_pow
    }

    /// Creates a new smoother with an explicit raw per-sample `alpha` coefficient (`0.0..=1.0`).
    ///
    /// # Sample-Rate Invariance Warning
    ///
    /// A fixed `alpha` yields a physical smoothing time that changes inversely with sample rate
    /// (twice as fast at `96 kHz` as at `48 kHz`), and passing a duration in seconds directly as
    /// `alpha` is a bug. Prefer [`Self::new_with_time_constant_f32`] / [`Self::new_with_time_constant`]
    /// paired with [`Self::set_alpha_from_time_constant_f32`] inside `activate_impl` / sample-rate updates.
    #[must_use]
    pub fn new(initial: f32, alpha: f32) -> Self {
        let clean_init = if initial.is_finite() { initial } else { 0.0 };
        let clean_alpha = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Self {
            current: clean_init,
            target: clean_init,
            alpha: clean_alpha,
            beta_pow: Self::compute_beta_pow(clean_alpha),
        }
    }

    /// Creates a new smoother from an `f32` time constant (seconds) and `f32` sample rate (Hz)
    /// without `f64` conversions (`0` Cortex-M33 `__aeabi_f2d` calls).
    #[inline]
    #[must_use]
    pub fn new_with_time_constant_f32(
        initial: f32,
        time_constant_s: f32,
        sample_rate_hz: f32,
    ) -> Self {
        let clean_init = if initial.is_finite() { initial } else { 0.0 };
        let alpha = Self::alpha_from_time_constant_f32(time_constant_s, sample_rate_hz);
        Self {
            current: clean_init,
            target: clean_init,
            alpha,
            beta_pow: Self::compute_beta_pow(alpha),
        }
    }

    /// Recalculates `alpha` and `beta_pow` from an `f32` time constant (seconds) and `f32` sample rate (Hz)
    /// without `f64` conversions (`0` Cortex-M33 `__aeabi_f2d` calls).
    #[inline]
    pub fn set_alpha_from_time_constant_f32(&mut self, time_constant_s: f32, sample_rate_hz: f32) {
        let alpha = Self::alpha_from_time_constant_f32(time_constant_s, sample_rate_hz);
        self.alpha = alpha;
        self.beta_pow = Self::compute_beta_pow(alpha);
    }

    /// Creates a new smoother with a sample-rate-aware time constant.
    #[must_use]
    pub fn new_with_time_constant(initial: f32, time_constant_s: f32, sample_rate: f64) -> Self {
        let clean_init = if initial.is_finite() { initial } else { 0.0 };
        let alpha = Self::compute_alpha(time_constant_s, sample_rate);
        Self {
            current: clean_init,
            target: clean_init,
            alpha,
            beta_pow: Self::compute_beta_pow(alpha),
        }
    }

    /// Recalculates alpha when the sample rate changes.
    pub fn set_alpha_from_time_constant(&mut self, time_constant_s: f32, sample_rate: f64) {
        self.alpha = Self::compute_alpha(time_constant_s, sample_rate);
        self.beta_pow = Self::compute_beta_pow(self.alpha);
    }

    #[inline]
    pub const fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target = target;
        } else if !self.target.is_finite() {
            self.target = 0.0;
        }
    }

    #[inline]
    pub const fn set_immediate(&mut self, value: f32) {
        let clean = if value.is_finite() { value } else { 0.0 };
        self.current = clean;
        self.target = clean;
    }

    #[inline]
    pub fn process(&mut self) -> f32 {
        if !self.target.is_finite() {
            self.target = 0.0;
        }
        if !self.current.is_finite() {
            self.current = self.target;
            return self.current;
        }
        if self.current == self.target {
            return self.current;
        }
        let next = self.current + self.alpha * (self.target - self.current);
        if (next - self.target).abs() < SNAP_EPSILON || (next == self.current && self.alpha > 0.0) {
            self.current = self.target;
        } else {
            self.current = next;
        }
        // Snap to zero if value is extremely small to avoid denormals.
        if self.current.abs() < DENORMAL_FLOOR {
            self.current = 0.0;
        }
        self.current
    }

    #[inline]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        (self.current - self.target).abs() == 0.0
    }

    /// Advance the smoother by `n` samples analytically using the
    /// closed-form solution: `current = target + (current - target) * beta^n`.
    ///
    /// This is O(log n) instead of O(n) and is ideal when only the
    /// final smoothed value is needed (e.g., block-constant parameters).
    #[inline]
    pub fn advance_n(&mut self, n: usize) -> f32 {
        if !self.target.is_finite() {
            self.target = 0.0;
        }
        if !self.current.is_finite() {
            self.current = self.target;
            return self.current;
        }
        if n == 0 || (self.current - self.target).abs() == 0.0 {
            return self.current;
        }
        // beta = 1 - alpha; after n steps: current = target + (current - target) * beta^n
        let beta = 1.0 - self.alpha;
        // Use repeated squaring for beta^n (fast exponentiation)
        let beta_n = {
            let mut base = beta;
            let mut exp = n;
            let mut result = 1.0_f32;
            while exp > 0 {
                if exp & 1 == 1 {
                    result *= base;
                }
                base *= base;
                exp >>= 1;
            }
            result
        };
        self.current = self.target + (self.current - self.target) * beta_n;
        if (self.current - self.target).abs() < SNAP_EPSILON {
            self.current = self.target;
        }
        if self.current.abs() < DENORMAL_FLOOR {
            self.current = 0.0;
        }
        self.current
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector(&mut self) -> f32x8 {
        use wide::f32x8;
        if !self.target.is_finite() {
            self.target = 0.0;
        }
        if !self.current.is_finite() {
            self.current = self.target;
        }
        let current = f32x8::splat(self.current);
        let target = f32x8::splat(self.target);
        let beta_pow = f32x8::from(&self.beta_pow[..]);

        let res = current * beta_pow + target * (f32x8::splat(1.0) - beta_pow);

        // Update self.current to the last value (current_8)
        self.current = self.current * self.beta_pow[7] + self.target * (1.0 - self.beta_pow[7]);

        // Check if close to target
        if (self.current - self.target).abs() < SNAP_EPSILON {
            self.current = self.target;
        }

        // Snap to zero if value is extremely small to avoid denormals.
        if self.current.abs() < DENORMAL_FLOOR {
            self.current = 0.0;
        }

        res
    }

    #[inline]
    #[must_use]
    pub fn is_active(&self) -> bool {
        (self.current - self.target).abs() > 0.0001
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::denormal::ScopedFlushDenormal;

    #[test]
    fn test_parameter_smoother_denormal() {
        let _guard = ScopedFlushDenormal::new();
        let mut smoother = ParameterSmoother::new(1e-5, 0.5);
        smoother.set_target(1e-41);

        for _ in 0..100 {
            smoother.process();
        }

        assert_eq!(smoother.current, 0.0);
    }

    #[test]
    #[cfg(feature = "simd")]
    fn test_parameter_smoother_vector_denormal() {
        let _guard = ScopedFlushDenormal::new();
        let mut smoother = ParameterSmoother::new(1e-5, 0.5);
        smoother.set_target(1e-41);

        for _ in 0..100 {
            smoother.process_vector();
        }

        assert_eq!(smoother.current, 0.0);
    }

    #[test]
    fn test_parameter_smoother_converges_to_target() {
        let mut smoother = ParameterSmoother::new(0.0, 0.1);
        smoother.set_target(1.0);

        for _ in 0..1000 {
            smoother.process();
        }

        assert!(
            (smoother.current - 1.0).abs() < 1e-5,
            "Smoother should converge to target 1.0, got {}",
            smoother.current
        );
    }

    #[test]
    fn test_parameter_smoother_never_stalls_on_ulp_rounding() {
        let mut sm = ParameterSmoother::new_with_time_constant(0.0, 0.01, 44_100.0);
        sm.set_target(0.5);
        for _ in 0..44_100 {
            sm.process();
        }
        assert_eq!(sm.current, 0.5);
        assert!(sm.is_settled());

        let mut sm_hf = ParameterSmoother::new_with_time_constant(200.0, 0.01, 48_000.0);
        sm_hf.set_target(20_000.0);
        for _ in 0..48_000 {
            sm_hf.process();
        }
        assert_eq!(sm_hf.current, 20_000.0);
        assert!(sm_hf.is_settled());
    }

    #[test]
    fn test_parameter_smoother_set_immediate() {
        let mut smoother = ParameterSmoother::new(0.0, 0.1);
        smoother.set_immediate(0.75);

        assert!(
            (smoother.current - 0.75).abs() < f32::EPSILON,
            "set_immediate should set current to 0.75, got {}",
            smoother.current
        );
        assert!(
            (smoother.target - 0.75).abs() < f32::EPSILON,
            "set_immediate should set target to 0.75, got {}",
            smoother.target
        );
        assert!(
            !smoother.is_active(),
            "Smoother should not be active after set_immediate"
        );
    }

    #[test]
    fn test_parameter_smoother_is_active() {
        let mut smoother = ParameterSmoother::new(0.0, 0.01);
        assert!(!smoother.is_active(), "Smoother should start inactive");

        smoother.set_target(1.0);
        assert!(
            smoother.is_active(),
            "Smoother should be active after setting a different target"
        );

        // After many iterations, it should reach target and become inactive
        for _ in 0..10_000 {
            smoother.process();
        }
        assert!(
            !smoother.is_active(),
            "Smoother should be inactive after converging"
        );
    }

    #[test]
    fn test_advance_n_matches_sequential_process() {
        // advance_n should produce the same result as calling process() N times
        let alpha = 0.05;
        let initial = 0.0;
        let target = 1.0;
        let n = 256;

        // Method 1: sequential process()
        let mut seq = ParameterSmoother::new(initial, alpha);
        seq.set_target(target);
        for _ in 0..n {
            seq.process();
        }

        // Method 2: advance_n
        let mut batch = ParameterSmoother::new(initial, alpha);
        batch.set_target(target);
        batch.advance_n(n);

        assert!(
            (seq.current - batch.current).abs() < 1e-4,
            "advance_n({n}) should match {n}x process(): sequential={}, batch={}",
            seq.current,
            batch.current
        );
    }

    #[test]
    fn test_ramp_to_zero_snaps_to_exact_zero() {
        /// Mixer channel gain smoother: unity-ish start, alpha 0.01 per sample.
        const START_GAIN: f32 = 0.8;
        const ALPHA: f32 = 0.01;
        /// `0.8 * 0.99^n < SNAP_EPSILON` for n = ln(0.8 / 1e-6) / -ln(0.99) ≈ `1_353`.
        const MAX_RAMP_SAMPLES: usize = 1_360;
        /// Block size used by block-constant consumers such as the mixer.
        const BLOCK: usize = 64;

        let mut per_sample = ParameterSmoother::new(START_GAIN, ALPHA);
        per_sample.set_target(0.0);
        let reached = (0..MAX_RAMP_SAMPLES).any(|_| per_sample.process() == 0.0);
        assert!(reached, "per-sample ramp must land on exact 0.0");

        let mut per_block = ParameterSmoother::new(START_GAIN, ALPHA);
        per_block.set_target(0.0);
        let blocks = MAX_RAMP_SAMPLES.div_ceil(BLOCK);
        let reached_block = (0..blocks).any(|_| per_block.advance_n(BLOCK) == 0.0);
        assert!(reached_block, "block ramp must land on exact 0.0");
        assert!(!per_block.is_active());
    }

    #[test]
    fn test_advance_n_edge_cases() {
        let mut smoother = ParameterSmoother::new(0.5, 0.1);
        smoother.set_target(1.0);

        // n=0 should not change anything
        let before = smoother.current;
        smoother.advance_n(0);
        assert_eq!(smoother.current, before, "advance_n(0) should be a no-op");

        // n=1 should match a single process() call
        let mut single = ParameterSmoother::new(0.5, 0.1);
        single.set_target(1.0);
        single.process();

        let mut batch1 = ParameterSmoother::new(0.5, 0.1);
        batch1.set_target(1.0);
        batch1.advance_n(1);

        assert!(
            (single.current - batch1.current).abs() < 1e-6,
            "advance_n(1) should match process(): single={}, batch={}",
            single.current,
            batch1.current
        );
    }

    #[test]
    fn test_parameter_smoother_ignores_non_finite_targets() {
        let mut s = ParameterSmoother::new(0.25, 0.5);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            s.set_target(bad);
            let out = s.process();
            assert!(out.is_finite());
        }
        s.set_immediate(f32::NAN);
        assert_eq!(s.process(), 0.0);
        assert_eq!(s.advance_n(8), 0.0);
    }
}
