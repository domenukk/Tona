//! Validates that `OscillatorNode` phase drift stays within 1 sample after
//! 10+ seconds of continuous 440 Hz rendering at 48 kHz.

#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::oscillator::OscillatorNode;

mod harness;
use harness::TestHarness;

/// Verifies accumulated f32 phase drift stays below 1 sample over 10s at 440 Hz.
#[test]
fn test_oscillator_phase_drift_10s_440hz() {
    let sample_rate: f64 = 48_000.0;
    let mut harness = TestHarness::new().with_sample_rate(sample_rate as f32);
    harness.set_playing(false);

    let mut osc = OscillatorNode::new(None);
    let freq: f64 = 440.0;
    let frames_per_block: usize = 1024;
    let duration_secs: f64 = 10.0;
    let num_blocks = ((sample_rate * duration_secs) / frames_per_block as f64).ceil() as usize;

    for _ in 0..num_blocks {
        let controls = vec![
            harness.create_control(freq as f32), // freq
            harness.create_control(0.5),         // pw
            harness.create_control(0.0),         // waveform (sine)
            harness.create_control(0.0),         // oversample
        ];
        let out = harness.process(&mut osc, controls, frames_per_block);
        assert_eq!(out.len(), 1);
        assert_eq!(
            TestHarness::get_audio_data(&out[0]).len(),
            frames_per_block * harness.channels
        );
    }

    // Compute expected phase analytically.
    let total_samples = (frames_per_block * num_blocks) as f64;
    let total_cycles = freq * total_samples / sample_rate;
    let expected_phase = (total_cycles % 1.0) as f32;

    let actual_phase = osc.osc.phase;

    // Compute the shortest phase distance (handles wrap-around near 0/1 boundary).
    let mut phase_error = (actual_phase - expected_phase).abs();
    if phase_error > 0.5 {
        phase_error = 1.0 - phase_error;
    }

    // Convert phase error to sample drift: error_fraction × (sample_rate / freq).
    let samples_per_cycle = sample_rate / freq;
    let drift_samples = f64::from(phase_error) * samples_per_cycle;

    println!(
        "Phase drift after {duration_secs}s @ {freq} Hz: \
         actual={actual_phase:.6}, expected={expected_phase:.6}, \
         error={phase_error:.6} ({drift_samples:.4} samples)"
    );

    assert!(
        drift_samples < 1.0,
        "Phase drift exceeds 1 sample after {duration_secs}s: \
         drift = {drift_samples:.4} samples (phase_error = {phase_error:.6})"
    );
}
