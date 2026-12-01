use alloc::vec::Vec;

use crate::fast_math::ext::FastMathExt;

/// Quantize a sample to a given number of levels.
#[inline]
#[must_use]
pub fn quantize(sample: f32, levels: f32) -> f32 {
    let levels = if levels.is_finite() && levels > 0.0 {
        levels.clamp(1.0, 65536.0)
    } else {
        1.0
    };
    (sample * levels).fast_round() / levels
}

/// Sample and hold decimator.
#[derive(Debug, Clone)]
pub struct Decimator {
    counter: f32,
    held_samples: Vec<f32>,
}

impl Decimator {
    #[must_use]
    pub fn new(channels: usize) -> Self {
        Self {
            counter: 0.0,
            held_samples: alloc::vec![0.0; channels.max(32)],
        }
    }

    pub fn resize(&mut self, channels: usize) {
        if self.held_samples.capacity() < channels {
            self.held_samples
                .reserve(channels - self.held_samples.len());
        }
        if self.held_samples.len() < channels {
            self.held_samples.resize(channels, 0.0);
        }
    }

    #[inline]
    pub fn process_block(&mut self, buf: &mut [f32], frames: usize, channels: usize, step: f32) {
        let safe_channels = channels.min(self.held_samples.len());
        for i in 0..frames {
            self.counter += 1.0;
            let do_sample = self.counter >= step;
            if do_sample {
                self.counter -= step;
            }

            for (ch, held) in self.held_samples.iter_mut().enumerate().take(safe_channels) {
                let idx = i * channels + ch;
                if idx >= buf.len() {
                    break;
                }
                if do_sample {
                    *held = buf[idx];
                } else {
                    buf[idx] = *held;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── quantize ──

    #[test]
    fn test_quantize_unity_levels() {
        // With 1 level, values are rounded to nearest integer
        // fast_round(0.5) = floor(1.0) = 1.0, so quantize(0.5, 1.0) = 1.0
        assert_eq!(quantize(0.5, 1.0), 1.0);
        // fast_round(-0.3) = floor(0.2) = 0.0
        assert_eq!(quantize(-0.3, 1.0), 0.0);
    }

    #[test]
    fn test_quantize_high_levels_preserves_signal() {
        // With very high level count, output should be close to input
        let val = 0.7;
        let result = quantize(val, 65536.0);
        assert!((result - val).abs() < 0.001);
    }

    #[test]
    fn test_quantize_clamps_levels() {
        // Levels below 1 should be clamped to 1
        // quantize(0.5, 0.0) → levels clamped to 1.0 → fast_round(0.5) = 1.0
        assert_eq!(quantize(0.5, 0.0), 1.0);
    }

    #[test]
    fn test_quantize_nan_levels_defaults_to_one() {
        // NaN is not finite → defaults to 1 level
        // quantize(0.5, NaN) → fast_round(0.5) = 1.0
        let result = quantize(0.5, f32::NAN);
        assert_eq!(result, 1.0);
    }

    #[test]
    fn test_quantize_negative_sample() {
        let result = quantize(-0.5, 4.0);
        // -0.5 * 4 = -2.0, round = -2.0, / 4 = -0.5
        assert!((result - (-0.5)).abs() < 0.01);
    }

    #[test]
    fn test_quantize_zero() {
        assert_eq!(quantize(0.0, 100.0), 0.0);
    }

    // ── Decimator ──

    #[test]
    fn test_decimator_new() {
        let dec = Decimator::new(2);
        assert!(dec.held_samples.len() >= 2);
    }

    #[test]
    fn test_decimator_step_1_passthrough() {
        // With step=1.0, every sample should pass through unchanged
        let mut dec = Decimator::new(1);
        let mut buf = vec![1.0, 2.0, 3.0, 4.0];
        let original = buf.clone();
        dec.process_block(&mut buf, 4, 1, 1.0);
        assert_eq!(buf, original);
    }

    #[test]
    fn test_decimator_step_2_holds() {
        // With step=2.0, only every other sample should update
        let mut dec = Decimator::new(1);
        let mut buf = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        dec.process_block(&mut buf, 6, 1, 2.0);
        // Sample-and-hold should produce fewer unique values than the input.
        let unique: alloc::collections::BTreeSet<u32> = buf.iter().map(|x| x.to_bits()).collect();
        assert!(unique.len() < 6, "Decimation should reduce unique values");
    }

    #[test]
    fn test_decimator_resize() {
        let mut dec = Decimator::new(1);
        dec.resize(4);
        assert!(dec.held_samples.len() >= 4);
    }

    #[test]
    fn test_decimator_stereo() {
        let mut dec = Decimator::new(2);
        let mut buf = vec![1.0, 2.0, 3.0, 4.0]; // 2 frames, 2 channels
        dec.process_block(&mut buf, 2, 2, 1.0);
        // With step=1.0 every frame triggers — output should equal input
        assert_eq!(buf, vec![1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn test_decimator_empty_buffer() {
        let mut dec = Decimator::new(1);
        let mut buf: Vec<f32> = vec![];
        dec.process_block(&mut buf, 0, 1, 1.0);
        assert_eq!(buf.len(), 0);
    }
}
