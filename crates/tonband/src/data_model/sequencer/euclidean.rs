/// Generates a Euclidean rhythm using the Bjorklund algorithm.
/// Distributes `k` pulses as evenly as possible over `n` total steps.
#[must_use]
pub fn generate_euclidean(k: usize, n: usize) -> alloc::vec::Vec<bool> {
    if k == 0 {
        return alloc::vec![false; n];
    }
    if k >= n {
        return alloc::vec![true; n];
    }

    let mut pattern = alloc::vec::Vec::with_capacity(n);
    let mut bucket = 0;

    for _ in 0..n {
        bucket += k;
        if bucket >= n {
            bucket -= n;
            pattern.push(true);
        } else {
            pattern.push(false);
        }
    }

    pattern
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec::Vec};

    use super::*;

    /// Helper: convert a bool pattern to a bit string for readable assertions.
    fn pattern_to_bits(pattern: &[bool]) -> String {
        pattern.iter().map(|&b| if b { '1' } else { '0' }).collect()
    }

    #[test]
    fn test_euclidean_3_8() {
        let pattern = generate_euclidean(3, 8);
        assert_eq!(pattern.len(), 8);
        let pulse_count: usize = pattern.iter().filter(|&&b| b).count();
        assert_eq!(
            pulse_count,
            3,
            "E(3,8) should have 3 pulses: {}",
            pattern_to_bits(&pattern)
        );
    }

    #[test]
    fn test_euclidean_5_8() {
        let pattern = generate_euclidean(5, 8);
        assert_eq!(pattern.len(), 8);
        let pulse_count: usize = pattern.iter().filter(|&&b| b).count();
        assert_eq!(
            pulse_count,
            5,
            "E(5,8) should have 5 pulses: {}",
            pattern_to_bits(&pattern)
        );
    }

    #[test]
    fn test_euclidean_4_12() {
        let pattern = generate_euclidean(4, 12);
        assert_eq!(pattern.len(), 12);
        let pulse_count: usize = pattern.iter().filter(|&&b| b).count();
        assert_eq!(
            pulse_count,
            4,
            "E(4,12) should have 4 pulses: {}",
            pattern_to_bits(&pattern)
        );
    }

    #[test]
    fn test_euclidean_zero_pulses() {
        let pattern = generate_euclidean(0, 8);
        assert_eq!(pattern.len(), 8);
        assert!(pattern.iter().all(|&b| !b), "E(0,8) should be all rests");
    }

    #[test]
    fn test_euclidean_full_pulses() {
        let pattern = generate_euclidean(8, 8);
        assert_eq!(pattern.len(), 8);
        assert!(pattern.iter().all(|&b| b), "E(8,8) should be all hits");
    }

    #[test]
    fn test_euclidean_k_exceeds_n() {
        let pattern = generate_euclidean(10, 5);
        assert_eq!(pattern.len(), 5);
        assert!(
            pattern.iter().all(|&b| b),
            "E(10,5) should be all hits: {}",
            pattern_to_bits(&pattern)
        );
    }

    #[test]
    fn test_euclidean_1_4() {
        let pattern = generate_euclidean(1, 4);
        assert_eq!(pattern.len(), 4);
        let pulse_count: usize = pattern.iter().filter(|&&b| b).count();
        assert_eq!(
            pulse_count,
            1,
            "E(1,4) should have 1 pulse: {}",
            pattern_to_bits(&pattern)
        );
    }

    #[test]
    fn test_euclidean_even_distribution() {
        // E(4,16) = 4 pulses evenly distributed in 16 steps
        let pattern = generate_euclidean(4, 16);
        let pulse_count: usize = pattern.iter().filter(|&&b| b).count();
        assert_eq!(pulse_count, 4);

        // Check spacing is even: every 4th step should be a pulse
        let positions: Vec<usize> = pattern
            .iter()
            .enumerate()
            .filter(|&(_, &b)| b)
            .map(|(i, _)| i)
            .collect();
        for window in positions.windows(2) {
            let gap = window[1] - window[0];
            assert_eq!(gap, 4, "E(4,16) spacing should be 4, got {gap}");
        }
    }
}
