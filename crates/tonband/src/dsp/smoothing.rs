use core::f32::consts::PI;

/// A simple one-pole TPT (Topology Preserving Transform) smoother.
///
/// Provides smooth, click-free parameter transitions with a predictable time constant.
#[derive(Debug, Clone, Copy)]
pub struct Smoother {
    value: f32,
    target: f32,
    g: f32,
    s: f32,
}

impl Default for Smoother {
    fn default() -> Self {
        Self::new(0.0, 44100.0, 10.0)
    }
}

impl Smoother {
    /// Creates a new smoother with initial value, sample rate, and time constant (ms).
    #[must_use]
    pub fn new(initial_value: f32, sample_rate: f64, time_constant_ms: f32) -> Self {
        let mut s = Self {
            value: initial_value,
            target: initial_value,
            g: 0.0,
            s: 0.0,
        };
        s.set_time_constant(sample_rate, time_constant_ms);
        s.reset(initial_value);
        s
    }

    /// Resets the smoother to a specific value immediately.
    #[inline]
    pub const fn reset(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.s = value;
    }

    /// Sets a new target value.
    #[inline]
    pub const fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Sets the smoothing time constant in milliseconds.
    ///
    /// A `sample_rate` of zero or negative is clamped to a safe minimum to avoid
    /// division-by-zero or NaN in the TPT coefficient calculation.
    pub fn set_time_constant(&mut self, sample_rate: f64, time_constant_ms: f32) {
        // One-pole TPT coefficient: g = tan(pi * fc / fs), where fc = 1/(2*pi*tau), tau = time_constant_ms/1000
        const MIN_SAMPLE_RATE: f64 = 1.0;
        let safe_sr = if sample_rate >= MIN_SAMPLE_RATE {
            sample_rate
        } else {
            MIN_SAMPLE_RATE
        };
        let tau = (time_constant_ms * 0.001).max(0.0001);
        let fc = 1.0 / (2.0 * PI * tau);
        let arg = PI * fc / safe_sr as f32;
        self.g = arg / (1.0 + arg); // Simplified approximation for low fc
    }

    /// Processes one sample and returns the smoothed value.
    #[inline(always)]
    pub fn next_val(&mut self) -> f32 {
        // v = (target - s) * g value = v + s s = value + v
        let v = (self.target - self.s) * self.g;
        self.value = v + self.s;
        self.s = self.value + v;
        self.value
    }

    /// Processes a block of samples.
    #[inline]
    pub fn next_block(&mut self, output: &mut [f32]) {
        for sample in output.iter_mut() {
            *sample = self.next_val();
        }
    }

    /// Returns the current smoothed value.
    #[inline]
    #[must_use]
    pub const fn value(&self) -> f32 {
        self.value
    }

    /// Returns true if the smoother has effectively reached its target.
    #[inline]
    #[must_use]
    pub fn is_steady(&self) -> bool {
        (self.value - self.target).abs() < 1e-5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_smoother_initial_value() {
        let smoother = Smoother::new(1.0, 44100.0, 10.0);
        assert_eq!(smoother.value(), 1.0);
        assert!(smoother.is_steady());
    }

    #[test]
    fn test_smoother_approach_target() {
        let mut smoother = Smoother::new(0.0, 44100.0, 10.0);
        smoother.set_target(1.0);

        let val1 = smoother.next_val();
        assert!(val1 > 0.0);
        assert!(val1 < 1.0);

        let val2 = smoother.next_val();
        assert!(val2 > val1);

        // Run for a while
        for _ in 0..15000 {
            smoother.next_val();
        }

        assert!((smoother.value() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn test_smoother_reset() {
        let mut smoother = Smoother::new(0.0, 44100.0, 10.0);
        smoother.set_target(1.0);
        smoother.next_val();

        smoother.reset(0.5);
        assert_eq!(smoother.value(), 0.5);
        assert!(smoother.is_steady());
    }

    #[test]
    fn test_smoother_default() {
        let smoother = Smoother::default();
        assert_eq!(smoother.value(), 0.0);
        assert!(smoother.is_steady());
    }

    #[test]
    fn test_smoother_next_block() {
        let mut smoother = Smoother::new(0.0, 44100.0, 10.0);
        smoother.set_target(1.0);
        let mut output = [0.0f32; 128];
        smoother.next_block(&mut output);
        // All values should be monotonically increasing
        for i in 1..128 {
            assert!(
                output[i] >= output[i - 1],
                "Block output should be monotonically increasing toward target"
            );
        }
        assert!(output[127] > 0.0, "Should have moved toward target");
    }

    #[test]
    fn test_smoother_bidirectional() {
        let mut smoother = Smoother::new(1.0, 44100.0, 10.0);
        smoother.set_target(0.0);
        for _ in 0..15000 {
            smoother.next_val();
        }
        assert!(
            (smoother.value() - 0.0).abs() < 1e-3,
            "Smoother should approach 0.0 from 1.0"
        );
    }

    #[test]
    fn test_smoother_set_time_constant_zero_sr() {
        // Zero sample rate should be clamped safely and not panic/NaN
        let mut smoother = Smoother::new(0.0, 44100.0, 10.0);
        smoother.set_time_constant(0.0, 10.0);
        smoother.set_target(1.0);
        let val = smoother.next_val();
        assert!(
            val.is_finite(),
            "Should produce finite values even with zero sample rate"
        );
    }

    #[test]
    fn test_smoother_is_steady_after_many_samples() {
        // 0.1ms time constant gives g≈0.102, large enough for f32 to converge within 1e-5 tolerance.
        let mut smoother = Smoother::new(0.0, 44100.0, 0.1);
        smoother.set_target(1.0);
        for _ in 0..88200 {
            smoother.next_val();
        }
        assert!(smoother.is_steady());
    }
}
