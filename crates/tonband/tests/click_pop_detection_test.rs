//! Click/pop detection regression test for oscillator output continuity.

#![cfg(all(feature = "all_modules", feature = "std"))]

use tonband::modules::oscillator::OscillatorNode;

mod harness;
use harness::TestHarness;

/// Verify 10 seconds of sine oscillator output has no discontinuities above 0.3
/// (theoretical max delta for 880 Hz sine at 48 kHz is ~0.115).
#[test]
fn test_click_pop_detection_gain_step() {
    let sample_rate = 48000.0_f32;
    let mut harness = TestHarness::new().with_sample_rate(sample_rate);
    harness.set_playing(false);

    let mut osc = OscillatorNode::new(None);

    let frames_per_block: usize = 256;
    let duration_secs = 10.0_f64;
    let total_blocks =
        ((f64::from(sample_rate) * duration_secs) / frames_per_block as f64).ceil() as usize;

    let mut all_samples: Vec<f32> = Vec::with_capacity(total_blocks * frames_per_block);

    for block_idx in 0..total_blocks {
        // Alternate frequency every ~0.5s (93 blocks) to exercise phase accumulator.
        let freq = if (block_idx / 93) % 2 == 0 {
            440.0
        } else {
            880.0
        };

        let controls = vec![
            harness.create_control(freq), // freq
            harness.create_control(0.5),  // pw
            harness.create_control(0.0),  // waveform (sine)
            harness.create_control(0.0),  // oversample
        ];
        let outputs = harness.process(&mut osc, controls, frames_per_block);
        if let Some(audio) = outputs.first() {
            let data = TestHarness::get_audio_data(audio);
            all_samples.extend_from_slice(&data);
        }
    }

    // Max sine derivative at 880 Hz / 48 kHz ≈ 0.115; use 0.3 as generous threshold.
    let threshold = 0.3_f32;
    let mut click_count = 0_usize;
    let mut max_diff = 0.0_f32;

    // Analyse per-channel to avoid cross-channel boundary jumps.
    let channels = 2_usize;
    let total_frames = all_samples.len() / channels;
    for ch in 0..channels {
        for frame in 1..total_frames {
            let prev = all_samples[(frame - 1) * channels + ch];
            let curr = all_samples[frame * channels + ch];
            let diff = (curr - prev).abs();
            if diff > max_diff {
                max_diff = diff;
            }
            if diff > threshold {
                click_count += 1;
            }
        }
    }

    println!(
        "Click/pop detection: {click_count} clicks detected \
         (threshold={threshold}), max_diff={max_diff:.6}, \
         total frames={total_frames}"
    );

    assert!(
        click_count == 0,
        "Detected {click_count} clicks/pops above threshold {threshold} — \
         max discontinuity was {max_diff:.6}"
    );
}
