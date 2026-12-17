#[derive(Debug, Clone)]
pub struct LiteEnvelopeFollower {
    current_level: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl Default for LiteEnvelopeFollower {
    fn default() -> Self {
        Self {
            current_level: 0.0,
            attack_coeff: 1.0,
            release_coeff: 0.1,
        }
    }
}

impl LiteEnvelopeFollower {
    #[inline]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.current_level = 0.0;
    }

    #[inline]
    pub const fn set_params(&mut self, attack_coeff: f32, release_coeff: f32) {
        self.attack_coeff = attack_coeff;
        self.release_coeff = release_coeff;
    }

    #[inline]
    pub fn process(&mut self, target: f32) -> f32 {
        if target > self.current_level {
            self.current_level += (target - self.current_level) * self.attack_coeff;
        } else {
            self.current_level += (target - self.current_level) * self.release_coeff;
        }

        // Prevent denormals, NaNs, and infinities.
        if !self.current_level.is_normal()
            && self.current_level != 0.0
            && (self.current_level.is_nan()
                || self.current_level.is_infinite()
                || self.current_level.abs() < 1e-15)
        {
            self.current_level = 0.0;
        }
        self.current_level
    }

    #[inline]
    #[must_use]
    pub const fn current_level(&self) -> f32 {
        self.current_level
    }

    #[inline]
    pub const fn set_level(&mut self, level: f32) {
        self.current_level = level;
    }

    /// Process a block of absolute input levels, writing envelope values to `output`.
    ///
    /// Envelope following is inherently serial (each output depends on the
    /// previous state), so this iterates sample-by-sample. Use
    /// `abs_buffer_simd` (when the `simd` feature is enabled) to compute
    /// absolute values before calling this method.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        for (inp, out) in input.iter().zip(output.iter_mut()) {
            *out = self.process(inp.abs());
        }
    }
}

#[cfg(feature = "simd")]
/// Compute absolute values of a buffer in-place using SIMD.
///
/// Processes 8 samples at a time via `f32x8::abs()`, then handles any
/// remainder with scalar `f32::abs()`.
#[inline]
pub fn abs_buffer_simd(buffer: &mut [f32]) {
    use wide::f32x8;

    /// Number of `f32` lanes in an `f32x8` vector.
    const LANES: usize = 8;

    let chunks = buffer.len() / LANES;
    for i in 0..chunks {
        let offset = i * LANES;
        let mut arr = [0.0f32; LANES];
        arr.copy_from_slice(&buffer[offset..offset + LANES]);
        let v = f32x8::from_array(arr).abs();
        let result: [f32; LANES] = v.into();
        buffer[offset..offset + LANES].copy_from_slice(&result);
    }
    for sample in &mut buffer[chunks * LANES..] {
        *sample = sample.abs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_envelope_follower_tracks_rising_amplitude() {
        let mut ef = LiteEnvelopeFollower::new();
        ef.set_params(1.0, 0.1); // instant attack

        // Feed increasing values; level should rise
        let out = ef.process(0.8);
        assert!(
            out > 0.5,
            "with attack_coeff=1.0, follower should reach near target, got {out}"
        );
    }

    #[test]
    fn test_envelope_follower_releases() {
        let mut ef = LiteEnvelopeFollower::new();
        ef.set_params(1.0, 0.5);

        // Ramp up first
        for _ in 0..100 {
            ef.process(1.0);
        }
        let peak = ef.current_level();
        assert!(peak > 0.9, "should reach near 1.0, got {peak}");

        // Now feed silence — level should decrease
        for _ in 0..100 {
            ef.process(0.0);
        }
        let after_release = ef.current_level();
        assert!(
            after_release < peak * 0.1,
            "after release level should be much lower: {after_release} vs peak {peak}"
        );
    }

    #[test]
    fn test_envelope_follower_handles_infinity() {
        let mut ef = LiteEnvelopeFollower::new();
        ef.set_level(f32::INFINITY);
        let out = ef.process(0.5);
        assert!(
            out.is_finite(),
            "should flush infinity to finite, got {out}"
        );
    }

    #[test]
    fn test_envelope_follower_handles_nan() {
        let mut ef = LiteEnvelopeFollower::new();
        ef.set_level(f32::NAN);
        let out = ef.process(0.5);
        assert!(!out.is_nan(), "should flush NaN, got {out}");
    }

    /// Verify that `process_block` matches sample-by-sample `process`.
    #[test]
    fn test_envelope_follower_block() {
        let mut ef_sample = LiteEnvelopeFollower::new();
        ef_sample.set_params(0.5, 0.1);
        let mut ef_block = ef_sample.clone();

        // Generate a test signal with both positive and negative values
        let input: alloc::vec::Vec<f32> = (0..32).map(|i| (i as f32 * 0.1).sin() * 0.8).collect();

        // Sample-by-sample reference
        let sample_out: alloc::vec::Vec<f32> =
            input.iter().map(|&s| ef_sample.process(s.abs())).collect();

        // Block processing
        let mut block_out = alloc::vec![0.0f32; input.len()];
        ef_block.process_block(&input, &mut block_out);

        for (i, (block, sample)) in block_out.iter().zip(sample_out.iter()).enumerate() {
            assert!(
                (block - sample).abs() < 1e-6,
                "Mismatch at sample {i}: block={block}, sample={sample}"
            );
        }
    }

    /// Verify that `abs_buffer_simd` matches scalar `abs()` for each element.
    #[cfg(feature = "simd")]
    #[test]
    fn test_abs_buffer_simd() {
        use super::abs_buffer_simd;

        let original: alloc::vec::Vec<f32> = (0..19)
            .map(|i| {
                if i % 2 == 0 {
                    i as f32 * 0.3
                } else {
                    -(i as f32) * 0.3
                }
            })
            .collect();

        let mut simd_buf = original.clone();
        abs_buffer_simd(&mut simd_buf);

        for (i, (&simd_val, &orig)) in simd_buf.iter().zip(original.iter()).enumerate() {
            assert!(
                (simd_val - orig.abs()).abs() < f32::EPSILON,
                "abs_buffer_simd mismatch at {i}: got {simd_val}, expected {}",
                orig.abs()
            );
        }
    }
}
