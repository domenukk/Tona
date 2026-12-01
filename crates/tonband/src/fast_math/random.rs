// ── Random ──────────────────────────────────────────────────────────────────

/// Fast conversion of a uniform 32-bit integer to a float in `[0.0, 1.0)`.
/// Uses IEEE 754 bit manipulation to avoid expensive float division.
#[inline]
#[must_use]
pub fn fast_random(rnd: u32) -> f32 {
    let bits = 0x3F80_0000 | (rnd >> 9);
    f32::from_bits(bits) - 1.0
}

/// Fast conversion of a uniform 32-bit integer to a float in `[-1.0, 1.0)`.
/// Uses IEEE 754 bit manipulation to avoid expensive float division.
#[inline]
#[must_use]
pub fn fast_random_sym(rnd: u32) -> f32 {
    let bits = 0x4000_0000 | (rnd >> 9);
    f32::from_bits(bits) - 3.0
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── fast_random [0, 1) ───────────────────────────────────────────────

    #[test]
    fn test_random_output_in_unit_range() {
        for seed in [0u32, 1, 42, 1000, u32::MAX / 2, u32::MAX] {
            let val = fast_random(seed);
            assert!(
                (0.0..1.0).contains(&val),
                "fast_random({seed}) = {val} not in [0, 1)"
            );
        }
    }

    #[test]
    fn test_random_reproducible() {
        let a = fast_random(12345);
        let b = fast_random(12345);
        assert_eq!(a, b, "Same seed must produce same output");
    }

    #[test]
    fn test_random_different_seeds_vary() {
        let a = fast_random(0);
        let b = fast_random(u32::MAX);
        // Different seeds should produce different outputs
        assert_ne!(a, b, "Different seeds should give different outputs");
    }

    // ── fast_random_sym [-1, 1) ──────────────────────────────────────────

    #[test]
    fn test_random_sym_output_in_symmetric_range() {
        for seed in [0u32, 1, 42, 1000, u32::MAX / 2, u32::MAX] {
            let val = fast_random_sym(seed);
            assert!(
                (-1.0..1.0).contains(&val),
                "fast_random_sym({seed}) = {val} not in [-1, 1)"
            );
        }
    }

    #[test]
    fn test_random_sym_reproducible() {
        let a = fast_random_sym(99999);
        let b = fast_random_sym(99999);
        assert_eq!(a, b, "Same seed must produce same output");
    }

    #[test]
    fn test_random_distribution_covers_range() {
        // Sample several evenly-spaced seeds and verify we get spread across the range.
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        for i in 0..256u32 {
            let seed = i.wrapping_mul(16_843_009); // spread across bit patterns
            let val = fast_random(seed);
            if val < min {
                min = val;
            }
            if val > max {
                max = val;
            }
        }
        // With 256 well-distributed seeds, we should cover most of [0, 1)
        assert!(min < 0.1, "min should be near 0, got {min}");
        assert!(max > 0.9, "max should be near 1, got {max}");
    }
}
