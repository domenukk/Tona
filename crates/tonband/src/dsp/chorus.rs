use core::f32::consts::{PI, TAU};

use crate::{
    dsp::delay::{DelayLine, Interpolation},
    fast_math::FastMathExt,
};

/// Maximum delay buffer length in seconds (50 ms).
const MAX_DELAY_SEC: f32 = 0.05;
/// Base (center) delay time in seconds (20 ms).
const BASE_DELAY_SEC: f32 = 0.02;
/// Maximum modulation width in seconds (10 ms at full depth).
const MOD_WIDTH_SEC: f32 = 0.01;
/// Minimum valid sample rate for chorus processing.
const MIN_SAMPLE_RATE: f32 = 1.0;

#[derive(Debug, Clone)]
pub struct Chorus {
    delay_l: DelayLine,
    delay_r: DelayLine,
    phase: f32,
    rate: f32,
    depth: f32,
    mix: f32,
    sample_rate: f32,
    sample_rate_inv: f32,
    base_delay: f32,
    mod_width: f32,
}

impl Chorus {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let max_delay = (MAX_DELAY_SEC * sample_rate) as usize;
        let mut delay_l = DelayLine::new(max_delay);
        let mut delay_r = DelayLine::new(max_delay);
        delay_l.interpolation = Interpolation::Linear;
        delay_r.interpolation = Interpolation::Linear;
        Self {
            delay_l,
            delay_r,
            phase: 0.0,
            rate: 1.0,
            depth: 0.5,
            mix: 0.5,
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            base_delay: BASE_DELAY_SEC * sample_rate,
            mod_width: MOD_WIDTH_SEC * sample_rate * 0.5,
        }
    }

    #[inline]
    pub fn set_params(&mut self, rate: f32, depth: f32, mix: f32) {
        self.rate = rate.max(0.0);
        self.depth = depth.clamp(0.0, 1.0);
        self.mix = mix.clamp(0.0, 1.0);
        self.mod_width = MOD_WIDTH_SEC * self.sample_rate * self.depth;
    }

    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = if sample_rate > MIN_SAMPLE_RATE {
            sample_rate
        } else {
            MIN_SAMPLE_RATE
        };
        self.sample_rate_inv = 1.0 / self.sample_rate;
        self.base_delay = BASE_DELAY_SEC * self.sample_rate;
        self.mod_width = MOD_WIDTH_SEC * self.sample_rate * self.depth;
    }

    /// Returns the currently configured sample rate in Hz.
    #[inline]
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Resets the chorus LFO phase and zeroes both delay lines in-place without allocating.
    pub fn reset(&mut self) {
        self.phase = 0.0;
        let cap_l = self.delay_l.capacity().next_power_of_two().max(2);
        self.delay_l.set_delay(1.0);
        for _ in 0..cap_l {
            self.delay_l.process(0.0);
        }
        let cap_r = self.delay_r.capacity().next_power_of_two().max(2);
        self.delay_r.set_delay(1.0);
        for _ in 0..cap_r {
            self.delay_r.process(0.0);
        }
    }

    #[inline]
    pub fn process(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let step = self.rate * self.sample_rate_inv;
        self.phase += step;
        self.phase -= self.phase.fast_floor();

        let lfo_l = crate::fast_math::fast_sin(self.phase * TAU);
        let lfo_r = crate::fast_math::fast_sin(self.phase * TAU + PI);

        let d_l = self.base_delay + lfo_l * self.mod_width;
        let d_r = self.base_delay + lfo_r * self.mod_width;

        self.delay_l.set_delay(d_l);
        self.delay_r.set_delay(d_r);

        let wet_l = self.delay_l.process(in_l);
        let wet_r = self.delay_r.process(in_r);

        let out_l = in_l * (1.0 - self.mix) + wet_l * self.mix;
        let out_r = in_r * (1.0 - self.mix) + wet_r * self.mix;

        (out_l, out_r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SAMPLE_RATE: f32 = 44100.0;

    #[test]
    fn test_chorus_output_differs_from_dry() {
        let mut chorus = Chorus::new(TEST_SAMPLE_RATE);
        chorus.set_params(1.0, 1.0, 0.5);

        // Feed a 440 Hz sine wave and compare wet vs dry
        let num_samples = 4096;
        let mut diff_sum = 0.0_f64;
        for i in 0..num_samples {
            let t = i as f32 / TEST_SAMPLE_RATE;
            let dry = (t * 440.0 * core::f32::consts::TAU).sin();
            let (out_l, _out_r) = chorus.process(dry, dry);
            diff_sum += (out_l as f64 - dry as f64).abs();
        }

        assert!(
            diff_sum > 1.0,
            "chorus should produce output different from dry input, total diff={diff_sum}"
        );
    }

    #[test]
    fn test_chorus_silence_produces_silence() {
        let mut chorus = Chorus::new(TEST_SAMPLE_RATE);
        for _ in 0..1000 {
            let (l, r) = chorus.process(0.0, 0.0);
            assert!(l.abs() < 1e-6, "left should be silent, got {l}");
            assert!(r.abs() < 1e-6, "right should be silent, got {r}");
        }
    }

    #[test]
    fn test_chorus_zero_mix_is_passthrough() {
        let mut chorus = Chorus::new(TEST_SAMPLE_RATE);
        chorus.set_params(1.0, 0.5, 0.0); // mix = 0 → dry only

        for i in 0..1000 {
            let t = i as f32 / TEST_SAMPLE_RATE;
            let dry = (t * 440.0 * core::f32::consts::TAU).sin();
            let (out_l, out_r) = chorus.process(dry, dry);
            assert!(
                (out_l - dry).abs() < 1e-5,
                "zero mix should pass through, got l={out_l} vs dry={dry}"
            );
            assert!(
                (out_r - dry).abs() < 1e-5,
                "zero mix should pass through, got r={out_r} vs dry={dry}"
            );
        }
    }

    #[test]
    fn test_chorus_full_mix_is_fully_wet() {
        let mut chorus = Chorus::new(TEST_SAMPLE_RATE);
        chorus.set_params(1.0, 0.5, 1.0); // mix = 1.0 → fully wet

        // Feed a sine wave and check that output differs from dry
        // (delayed signal should differ from original)
        let mut diff_count = 0;
        for i in 0..4096 {
            let t = i as f32 / TEST_SAMPLE_RATE;
            let dry = (t * 440.0 * core::f32::consts::TAU).sin();
            let (out_l, _out_r) = chorus.process(dry, dry);
            if (out_l - dry).abs() > 0.01 {
                diff_count += 1;
            }
        }

        assert!(
            diff_count > 100,
            "Full-wet chorus should differ from dry signal, only {diff_count} samples differed"
        );
    }

    #[test]
    fn test_chorus_output_always_finite() {
        let mut chorus = Chorus::new(TEST_SAMPLE_RATE);
        chorus.set_params(2.0, 1.0, 0.5);

        for i in 0..4096 {
            let t = i as f32 / TEST_SAMPLE_RATE;
            let input = (t * 1000.0 * core::f32::consts::TAU).sin();
            let (l, r) = chorus.process(input, input);
            assert!(l.is_finite(), "Left output at {i} is not finite: {l}");
            assert!(r.is_finite(), "Right output at {i} is not finite: {r}");
        }
    }
}
