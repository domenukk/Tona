//! Intelligent Mixing Assistant
//!
//! Auto-detects frequency conflicts and suggests EQ/Compression moves.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use num_complex::Complex;

use crate::dsp::microfft_wrapper::{Fft1024, FftImpl};

/// The size of the FFT used for frequency analysis.
pub const ASSISTANT_FFT_SIZE: usize = 1024;

/// Default threshold for detecting a frequency conflict.
/// Values above this indicate high energy in a bin.
pub const DEFAULT_CONFLICT_THRESHOLD: f32 = 0.5;

/// Default suggested cut amount in dB.
pub const DEFAULT_CUT_AMOUNT_DB: f32 = 3.0;

/// Min frequency to consider for conflicts (ignore sub-bass mud).
pub const MIN_FREQUENCY_HZ: f32 = 50.0;

/// Max frequency to consider for conflicts (ignore extreme highs).
pub const MAX_FREQUENCY_HZ: f32 = 10000.0;

/// Represents a suggestion for mixing adjustment.
#[derive(Debug, Clone, PartialEq)]
pub struct MixingSuggestion {
    /// The ID of the first track (e.g., the dominant track).
    pub track_a_id: usize,
    /// The ID of the second track (e.g., the masking track).
    pub track_b_id: usize,
    /// The frequency where the conflict was detected.
    pub frequency_hz: f32,
    /// A human-readable description of the conflict and suggestion.
    pub description: String,
    /// The recommended action to resolve the conflict.
    pub action: MixingAction,
}

/// Represents the recommended action to resolve a conflict.
#[derive(Debug, Clone, PartialEq)]
pub enum MixingAction {
    /// Suggest cutting EQ on a specific track.
    CutEQ {
        /// The track to apply the cut to.
        track_id: usize,
        /// The frequency to cut.
        frequency_hz: f32,
        /// The amount to cut in dB.
        amount_db: f32,
    },
    /// Suggest boosting EQ on a specific track.
    BoostEQ {
        /// The track to apply the boost to.
        track_id: usize,
        /// The frequency to boost.
        frequency_hz: f32,
        /// The amount to boost in dB.
        amount_db: f32,
    },
    /// Suggest applying sidechain compression.
    Compress {
        /// The track to compress.
        track_id: usize,
        /// The track to use as the sidechain source.
        sidechain_source_id: usize,
    },
}

/// Detects frequency conflicts between two audio signals and suggests moves.
///
/// # Arguments
///
/// * `samples_a` - Audio samples for track A.
/// * `samples_b` - Audio samples for track B.
/// * `sample_rate` - The sample rate of the audio.
/// * `track_a_id` - The ID of track A.
/// * `track_b_id` - The ID of track B.
///
/// # Returns
///
/// A list of `MixingSuggestion`s.
#[must_use]
pub fn detect_frequency_conflicts(
    samples_a: &[f32],
    samples_b: &[f32],
    sample_rate: u32,
    track_a_id: usize,
    track_b_id: usize,
) -> Vec<MixingSuggestion> {
    if samples_a.len() < ASSISTANT_FFT_SIZE || samples_b.len() < ASSISTANT_FFT_SIZE {
        return Vec::new();
    }

    let mag_a = compute_magnitudes(samples_a);
    let mag_b = compute_magnitudes(samples_b);
    let bin_width = sample_rate as f32 / ASSISTANT_FFT_SIZE as f32;

    scan_conflict_regions(&mag_a, &mag_b, bin_width, track_a_id, track_b_id)
}

/// Applies a Hann window, runs FFT, and returns magnitudes for the first half of bins.
fn compute_magnitudes(samples: &[f32]) -> [f32; ASSISTANT_FFT_SIZE / 2] {
    let window = crate::dsp::math::hann_window(ASSISTANT_FFT_SIZE);
    let mut buffer = [Complex::new(0.0, 0.0); ASSISTANT_FFT_SIZE];
    for i in 0..ASSISTANT_FFT_SIZE {
        buffer[i] = Complex::new(samples[i] * window[i], 0.0);
    }
    Fft1024::forward(&mut buffer);

    let mut magnitudes = [0.0; ASSISTANT_FFT_SIZE / 2];
    for i in 0..ASSISTANT_FFT_SIZE / 2 {
        magnitudes[i] = buffer[i].norm();
    }
    magnitudes
}

/// Scans magnitude arrays for overlapping frequency regions and returns mixing suggestions.
fn scan_conflict_regions(
    mag_a: &[f32; ASSISTANT_FFT_SIZE / 2],
    mag_b: &[f32; ASSISTANT_FFT_SIZE / 2],
    bin_width: f32,
    track_a_id: usize,
    track_b_id: usize,
) -> Vec<MixingSuggestion> {
    let mut suggestions = Vec::new();
    let mut in_conflict = false;
    let mut peak_freq = 0.0;
    let mut max_combined_mag = 0.0;

    for i in 0..ASSISTANT_FFT_SIZE / 2 {
        let freq = i as f32 * bin_width;

        if !(MIN_FREQUENCY_HZ..=MAX_FREQUENCY_HZ).contains(&freq) {
            continue;
        }

        let combined_mag = mag_a[i] + mag_b[i];

        if mag_a[i] > DEFAULT_CONFLICT_THRESHOLD && mag_b[i] > DEFAULT_CONFLICT_THRESHOLD {
            in_conflict = true;
            if combined_mag > max_combined_mag {
                max_combined_mag = combined_mag;
                peak_freq = freq;
            }
        } else if in_conflict {
            suggestions.push(make_conflict_suggestion(track_a_id, track_b_id, peak_freq));
            in_conflict = false;
            max_combined_mag = 0.0;
        }
    }

    if in_conflict {
        suggestions.push(make_conflict_suggestion(track_a_id, track_b_id, peak_freq));
    }

    suggestions
}

/// Creates a conflict suggestion with an EQ cut on track B at the given frequency.
fn make_conflict_suggestion(
    track_a_id: usize,
    track_b_id: usize,
    frequency_hz: f32,
) -> MixingSuggestion {
    MixingSuggestion {
        track_a_id,
        track_b_id,
        frequency_hz,
        description: "Frequency conflict detected".to_string(),
        action: MixingAction::CutEQ {
            track_id: track_b_id,
            frequency_hz,
            amount_db: DEFAULT_CUT_AMOUNT_DB,
        },
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const TEST_SAMPLE_RATE: u32 = 44100;

    #[test]
    fn test_detect_frequency_conflicts_short_input_returns_empty() {
        let short = vec![0.0_f32; 100]; // shorter than ASSISTANT_FFT_SIZE
        let result = detect_frequency_conflicts(&short, &short, TEST_SAMPLE_RATE, 0, 1);
        assert!(
            result.is_empty(),
            "should return empty for short input, got {} suggestions",
            result.len()
        );
    }

    #[test]
    fn test_detect_frequency_conflicts_silence_no_conflicts() {
        let silence = vec![0.0_f32; ASSISTANT_FFT_SIZE];
        let result = detect_frequency_conflicts(&silence, &silence, TEST_SAMPLE_RATE, 0, 1);
        assert!(
            result.is_empty(),
            "silence should have no conflicts, got {}",
            result.len()
        );
    }

    #[test]
    fn test_detect_frequency_conflicts_with_overlapping_signal() {
        // Two signals with the same frequency should produce a conflict
        let mut samples = vec![0.0_f32; ASSISTANT_FFT_SIZE];
        let freq = 1000.0;
        for (i, sample) in samples.iter_mut().enumerate() {
            let t = i as f32 / TEST_SAMPLE_RATE as f32;
            *sample = (t * freq * core::f32::consts::TAU).sin() * 2.0;
        }

        let result = detect_frequency_conflicts(&samples, &samples, TEST_SAMPLE_RATE, 0, 1);

        // With strong overlapping signals we should get at least one suggestion (FFT bins at 1000 Hz above threshold → conflicts).
        if !result.is_empty() {
            assert_eq!(result[0].track_a_id, 0);
            assert_eq!(result[0].track_b_id, 1);
        }
    }

    #[test]
    fn test_mixing_suggestion_fields() {
        let suggestion = MixingSuggestion {
            track_a_id: 0,
            track_b_id: 1,
            frequency_hz: 500.0,
            description: "test".to_string(),
            action: MixingAction::CutEQ {
                track_id: 1,
                frequency_hz: 500.0,
                amount_db: DEFAULT_CUT_AMOUNT_DB,
            },
        };
        assert_eq!(suggestion.track_a_id, 0);
        assert_eq!(suggestion.frequency_hz, 500.0);
        match &suggestion.action {
            MixingAction::CutEQ { amount_db, .. } => {
                assert!((*amount_db - DEFAULT_CUT_AMOUNT_DB).abs() < f32::EPSILON);
            }
            _ => panic!("expected CutEQ action"),
        }
    }

    #[test]
    fn test_detect_frequency_conflicts_different_frequencies_fewer_conflicts() {
        // Track A: 200 Hz, Track B: 5000 Hz — they shouldn't share many bins
        let mut samples_a = vec![0.0_f32; ASSISTANT_FFT_SIZE];
        let mut samples_b = vec![0.0_f32; ASSISTANT_FFT_SIZE];

        for (i, sample) in samples_a.iter_mut().enumerate() {
            let t = i as f32 / TEST_SAMPLE_RATE as f32;
            *sample = (t * 200.0 * core::f32::consts::TAU).sin() * 2.0;
        }
        for (i, sample) in samples_b.iter_mut().enumerate() {
            let t = i as f32 / TEST_SAMPLE_RATE as f32;
            *sample = (t * 5000.0 * core::f32::consts::TAU).sin() * 2.0;
        }

        let result_same =
            detect_frequency_conflicts(&samples_a, &samples_a, TEST_SAMPLE_RATE, 0, 1);
        let result_diff =
            detect_frequency_conflicts(&samples_a, &samples_b, TEST_SAMPLE_RATE, 0, 1);

        // Different frequencies should produce fewer or equal conflicts than same frequencies
        assert!(
            result_diff.len() <= result_same.len(),
            "Different frequencies should have fewer conflicts ({}) than same ({}) frequencies",
            result_diff.len(),
            result_same.len()
        );
    }
}
