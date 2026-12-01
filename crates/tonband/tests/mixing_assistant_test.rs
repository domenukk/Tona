#![cfg(feature = "all_modules")]

use tonband::dsp::mixing_assistant::{ASSISTANT_FFT_SIZE, detect_frequency_conflicts};

#[test]
fn test_frequency_conflict_detected() {
    let sample_rate = 44_100;
    let freq = 440.0; // A4

    // Generate two signals with the same frequency
    let mut samples_a = vec![0.0; ASSISTANT_FFT_SIZE];
    let mut samples_b = vec![0.0; ASSISTANT_FFT_SIZE];

    for i in 0..ASSISTANT_FFT_SIZE {
        let val = (i as f32 * 2.0 * std::f32::consts::PI * freq / sample_rate as f32).sin();
        samples_a[i] = val;
        samples_b[i] = val;
    }

    let suggestions = detect_frequency_conflicts(&samples_a, &samples_b, sample_rate, 0, 1);

    assert_ne!(suggestions.len(), 0);
    // Check if the suggestion targets the conflict frequency
    let suggestion = &suggestions[0];
    assert!(suggestion.frequency_hz > 400.0 && suggestion.frequency_hz < 480.0);
}

#[test]
fn test_no_frequency_conflict() {
    let sample_rate = 44_100;

    // Generate two signals with different frequencies
    let mut samples_a = vec![0.0; ASSISTANT_FFT_SIZE];
    let mut samples_b = vec![0.0; ASSISTANT_FFT_SIZE];

    for i in 0..ASSISTANT_FFT_SIZE {
        samples_a[i] = (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / sample_rate as f32).sin();
        samples_b[i] = (i as f32 * 2.0 * std::f32::consts::PI * 2000.0 / sample_rate as f32).sin();
    }

    let suggestions = detect_frequency_conflicts(&samples_a, &samples_b, sample_rate, 0, 1);

    // They should not conflict as they are at different frequencies
    assert_eq!(suggestions.len(), 0);
}
