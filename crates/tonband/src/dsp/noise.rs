#[cfg(feature = "simd")]
use wide::{f32x8, u32x8};

/// Xorshift32 left-shift amount (first step).
const XORSHIFT_LEFT_1: u32 = 13;
/// Xorshift32 right-shift amount (second step).
const XORSHIFT_RIGHT: u32 = 17;
/// Xorshift32 left-shift amount (third step).
const XORSHIFT_LEFT_2: u32 = 5;
/// 15-bit NES 2A03 / Game Boy LFSR mask (`0x7FFF`, period 32,767).
const LFSR15_MASK: u32 = 0x7FFF;
/// 7-bit NES 2A03 short-mode LFSR tap bit (bit 6, period 93/127 for metallic tonal noise).
const LFSR7_TAP_BIT: u32 = 6;

/// A lightweight SIMD-ready Noise generator.
#[derive(Debug, Clone)]
pub struct LiteNoise {
    #[cfg(feature = "simd")]
    state_simd: u32x8,
    #[cfg(not(feature = "simd"))]
    state: u32,
}

impl Default for LiteNoise {
    fn default() -> Self {
        #[cfg(feature = "simd")]
        {
            Self {
                state_simd: u32x8::from_array([
                    12_345,
                    123_456,
                    1_234_567,
                    12_345_678,
                    123_456_789,
                    234_567_890,
                    345_678_901,
                    456_789_012,
                ]),
            }
        }
        #[cfg(not(feature = "simd"))]
        {
            Self { state: 12345 }
        }
    }
}

impl LiteNoise {
    /// Seeds the PRNG state so newly spawned voices do not replay identical noise sequences.
    #[inline]
    pub const fn set_seed(&mut self, seed: u32) {
        let s = if seed == 0 { 12_345 } else { seed };
        #[cfg(feature = "simd")]
        {
            self.state_simd = u32x8::from_array([
                s,
                s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223) | 1,
                s.wrapping_mul(22_695_477).wrapping_add(1) | 1,
                s.wrapping_mul(1_103_515_245).wrapping_add(12_345) | 1,
                s.wrapping_mul(214_013).wrapping_add(2_531_011) | 1,
                s.wrapping_mul(134_775_813).wrapping_add(1) | 1,
                s.wrapping_mul(2_891_336_453).wrapping_add(7) | 1,
                s.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) | 1,
            ]);
        }
        #[cfg(not(feature = "simd"))]
        {
            self.state = s;
        }
    }

    #[cfg(not(feature = "simd"))]
    #[inline]
    pub fn process_sample(&mut self) -> f32 {
        // Xorshift PRNG
        self.state ^= self.state << XORSHIFT_LEFT_1;
        self.state ^= self.state >> XORSHIFT_RIGHT;
        self.state ^= self.state << XORSHIFT_LEFT_2;
        (self.state as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_vector(&mut self) -> f32x8 {
        self.state_simd ^= self.state_simd << XORSHIFT_LEFT_1;
        self.state_simd ^= self.state_simd >> XORSHIFT_RIGHT;
        self.state_simd ^= self.state_simd << XORSHIFT_LEFT_2;

        // Bit magic: convert 23 bits of random data into a float between 1.0 and 2.0
        let shifted = self.state_simd >> 9;
        let bits = shifted | u32x8::splat(0x3F80_0000);
        // SAFETY: `u32x8` and `f32x8` have identical size/alignment; the bit pattern produces valid IEEE 754 floats in [1.0, 2.0).
        let floats: f32x8 = unsafe { core::mem::transmute(bits) };

        // Scale to -1.0 .. 1.0
        (floats - f32x8::splat(1.5)) * f32x8::splat(2.0)
    }

    #[cfg(feature = "simd")]
    #[inline]
    pub fn process_sample(&mut self) -> f32 {
        // Fallback for sample-by-sample
        let states: [u32; 8] = self.state_simd.into();
        let mut first = states[0];
        first ^= first << XORSHIFT_LEFT_1;
        first ^= first >> XORSHIFT_RIGHT;
        first ^= first << XORSHIFT_LEFT_2;
        let mut new_states = states;
        new_states[0] = first;
        self.state_simd = u32x8::from_array(new_states);
        (first as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Generates a 1-bit hardware 15-bit LFSR noise sample (`-1.0` or `+1.0`, period 32,767)
    /// modeled after the NES 2A03 / Game Boy DMG long-mode polynomial (`bit0 ^ bit1`).
    #[inline]
    pub const fn process_lfsr15_sample(&mut self) -> f32 {
        let mut reg = self.lfsr_state() & LFSR15_MASK;
        if reg == 0 {
            reg = 1;
        }
        let feedback = (reg ^ (reg >> 1)) & 1;
        reg = (reg >> 1) | (feedback << 14);
        self.set_lfsr_state(reg);
        if (reg & 1) != 0 { 1.0 } else { -1.0 }
    }

    /// Generates a 1-bit hardware 7-bit short-mode LFSR metallic noise sample (`-1.0` or `+1.0`)
    /// modeled after the NES 2A03 short-mode polynomial (`bit0 ^ bit6`).
    #[inline]
    pub const fn process_lfsr7_sample(&mut self) -> f32 {
        let mut reg = self.lfsr_state() & LFSR15_MASK;
        if reg == 0 {
            reg = 1;
        }
        let feedback = (reg ^ (reg >> LFSR7_TAP_BIT)) & 1;
        reg = (reg >> 1) | (feedback << 14);
        self.set_lfsr_state(reg & LFSR15_MASK);
        if (reg & 1) != 0 { 1.0 } else { -1.0 }
    }

    #[inline]
    const fn lfsr_state(&self) -> u32 {
        #[cfg(feature = "simd")]
        {
            self.state_simd.to_array()[0]
        }
        #[cfg(not(feature = "simd"))]
        {
            self.state
        }
    }

    #[inline]
    const fn set_lfsr_state(&mut self, next: u32) {
        #[cfg(feature = "simd")]
        {
            let mut states = self.state_simd.to_array();
            states[0] = next;
            self.state_simd = u32x8::from_array(states);
        }
        #[cfg(not(feature = "simd"))]
        {
            self.state = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_noise_bounds_sample() {
        let mut noise = LiteNoise::default();
        let mut min_val = f32::MAX;
        let mut max_val = f32::MIN;

        for _ in 0..10_000 {
            let val = noise.process_sample();
            assert!((-1.0..=1.0).contains(&val), "Noise out of bounds: {val}");
            if val < min_val {
                min_val = val;
            }
            if val > max_val {
                max_val = val;
            }
        }

        // It's highly unlikely that 10k random numbers don't stretch near the boundaries
        assert!(min_val < -0.8, "Min value not small enough: {min_val}");
        assert!(max_val > 0.8, "Max value not large enough: {max_val}");
    }

    #[cfg(feature = "simd")]
    #[test]
    fn test_noise_bounds_vector() {
        let mut noise = LiteNoise::default();
        for _ in 0..1_000 {
            let vec = noise.process_vector();
            let arr: [f32; 8] = vec.into();
            for val in arr {
                assert!(
                    (-1.0..=1.0).contains(&val),
                    "Noise vector value out of bounds: {val}"
                );
            }
        }
    }

    #[test]
    fn test_noise_mean_near_zero() {
        let mut noise = LiteNoise::default();
        let n = 100_000;
        let mut sum = 0.0_f64;

        for _ in 0..n {
            sum += noise.process_sample() as f64;
        }

        let mean = sum / n as f64;
        assert!(mean.abs() < 0.05, "Noise mean should be near 0, got {mean}");
    }

    #[test]
    fn test_noise_consecutive_samples_differ() {
        let mut noise = LiteNoise::default();
        let mut prev = noise.process_sample();
        let mut all_same = true;

        for _ in 0..100 {
            let current = noise.process_sample();
            if (current - prev).abs() > f32::EPSILON {
                all_same = false;
                break;
            }
            prev = current;
        }

        assert!(!all_same, "Noise generator should produce varying values");
    }

    #[test]
    fn test_noise_output_always_finite() {
        let mut noise = LiteNoise::default();
        for i in 0..10_000 {
            let val = noise.process_sample();
            assert!(
                val.is_finite(),
                "Noise sample at iteration {i} is not finite: {val}"
            );
        }
    }

    #[test]
    fn test_lfsr15_and_lfsr7_hardware_noise_modes() {
        let mut noise15 = LiteNoise::default();
        noise15.set_seed(1);
        let mut pos_count = 0usize;
        let mut neg_count = 0usize;
        for _ in 0..4096 {
            let s = noise15.process_lfsr15_sample();
            assert!(s == 1.0 || s == -1.0, "LFSR15 must be bipolar 1-bit: {s}");
            if s > 0.0 {
                pos_count += 1;
            } else {
                neg_count += 1;
            }
        }
        assert!(pos_count > 1500 && neg_count > 1500);

        let mut noise7 = LiteNoise::default();
        noise7.set_seed(1);
        assert_eq!(noise7.lfsr_state() & LFSR15_MASK, 1);
        let mut seq = [0.0f32; 256];
        for (step_idx, slot) in seq.iter_mut().enumerate() {
            *slot = noise7.process_lfsr7_sample();
            assert!(*slot == 1.0 || *slot == -1.0);
            let step_num = step_idx + 1;
            let reg_state = noise7.lfsr_state() & LFSR15_MASK;
            if step_num < 93 {
                assert_ne!(
                    reg_state, 1,
                    "LFSR7 must not return to initial state 1 before step 93 (returned early at step {step_num})"
                );
            } else if step_num == 93 {
                assert_eq!(
                    reg_state, 1,
                    "LFSR7 must return to exact initial 15-bit register state 1 after 93 steps, got 0x{reg_state:04X}"
                );
            }
        }
        // 7-bit short mode has an exact 93-step period from step 0 with zero transient pre-period
        for i in 0..93 {
            assert!(
                (seq[i] - seq[i + 93]).abs() <= f32::EPSILON,
                "7-bit short-mode LFSR output must repeat with exact period 93 at index {i}"
            );
        }
    }
}
