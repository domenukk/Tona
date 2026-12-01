use core::f32::consts::TAU;

use crate::fast_math::ext::FastMathExt;

#[derive(Debug, Clone)]
pub struct Tremolo {
    phase: f32,
    rate: f32,
    depth: f32,
    sample_rate: f32,
    sample_rate_inv: f32,
}

impl Tremolo {
    #[inline]
    #[must_use]
    pub const fn new(sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            rate: 5.0,
            depth: 0.5,
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
        }
    }

    #[inline]
    pub const fn set_params(&mut self, rate: f32, depth: f32) {
        self.rate = rate;
        self.depth = depth;
    }

    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
        self.sample_rate_inv = 1.0 / sample_rate;
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let step = self.rate * self.sample_rate_inv;
        self.phase += step;
        self.phase -= self.phase.fast_floor();

        let lfo = crate::fast_math::fast_sin(self.phase * TAU) * 0.5 + 0.5;
        let gain = 1.0 - (self.depth * (1.0 - lfo));

        input * gain
    }

    #[inline]
    pub fn process_block(&mut self, buf: &mut [f32], frames: usize, channels: usize) {
        let step = self.rate * self.sample_rate_inv;
        for i in 0..frames {
            self.phase += step;
            self.phase -= self.phase.fast_floor();
            let lfo = crate::fast_math::fast_sin(self.phase * TAU) * 0.5 + 0.5;
            let gain = 1.0 - (self.depth * (1.0 - lfo));

            for ch in 0..channels {
                let idx = i * channels + ch;
                if idx < buf.len() {
                    buf[idx] *= gain;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const TEST_SAMPLE_RATE: f32 = 44100.0;

    #[test]
    fn test_tremolo_modulates_amplitude() {
        let mut trem = Tremolo::new(TEST_SAMPLE_RATE);
        trem.set_params(5.0, 1.0); // 5 Hz, full depth

        // Process one full cycle of the LFO (44100 / 5 = 8820 samples)
        let samples_per_cycle = (TEST_SAMPLE_RATE / 5.0) as usize;
        let mut min_gain = f32::MAX;
        let mut max_gain = f32::MIN;
        for _ in 0..samples_per_cycle {
            let out = trem.process(1.0);
            min_gain = min_gain.min(out);
            max_gain = max_gain.max(out);
        }

        // With full depth the gain should swing from ~0.0 to ~1.0
        assert!(min_gain < 0.1, "min gain should be near 0, got {min_gain}");
        assert!(max_gain > 0.9, "max gain should be near 1, got {max_gain}");
    }

    #[test]
    fn test_tremolo_zero_depth_is_passthrough() {
        let mut trem = Tremolo::new(TEST_SAMPLE_RATE);
        trem.set_params(5.0, 0.0); // depth = 0 → no modulation

        for _ in 0..1000 {
            let out = trem.process(0.75);
            assert!(
                (out - 0.75).abs() < 1e-5,
                "zero depth should pass through unchanged, got {out}"
            );
        }
    }

    #[test]
    fn test_tremolo_process_block() {
        let mut trem = Tremolo::new(TEST_SAMPLE_RATE);
        trem.set_params(10.0, 0.8);

        let frames = 256;
        let channels = 2;
        let mut buf = vec![1.0_f32; frames * channels];
        trem.process_block(&mut buf, frames, channels);

        // All output values should be within [0, 1] since input was 1.0
        for &s in &buf {
            assert!((0.0..=1.0 + 1e-5).contains(&s), "out-of-range sample: {s}");
        }
        // Not all samples should be 1.0 (modulation must change them)
        let all_one = buf.iter().all(|&s| (s - 1.0).abs() < 1e-5);
        assert!(!all_one, "block processing should modulate the signal");
    }

    #[test]
    fn test_tremolo_silence_input_produces_silence() {
        let mut trem = Tremolo::new(TEST_SAMPLE_RATE);
        trem.set_params(5.0, 1.0);

        for _ in 0..1000 {
            let out = trem.process(0.0);
            assert!(
                out.abs() < f32::EPSILON,
                "Silence input should produce silence, got {out}"
            );
        }
    }

    #[test]
    fn test_tremolo_set_sample_rate() {
        let mut trem = Tremolo::new(TEST_SAMPLE_RATE);
        trem.set_params(5.0, 1.0);
        trem.set_sample_rate(48000.0);

        // Process should still produce valid output at the new sample rate
        let samples_per_cycle = (48000.0 / 5.0) as usize;
        let mut min_gain = f32::MAX;
        let mut max_gain = f32::MIN;
        for _ in 0..samples_per_cycle {
            let out = trem.process(1.0);
            min_gain = min_gain.min(out);
            max_gain = max_gain.max(out);
        }

        assert!(
            min_gain < 0.1,
            "min gain should be near 0 at 48kHz, got {min_gain}"
        );
        assert!(
            max_gain > 0.9,
            "max gain should be near 1 at 48kHz, got {max_gain}"
        );
    }
}
