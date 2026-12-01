use tonband::{graph::GraphNode, modules::pitch_lock::PitchLockNode};

use crate::harness::TestHarness;

#[test]
fn test_pitch_lock_snaps_to_nearest_note() {
    let mut harness = TestHarness::new().with_channels(1); // 44100Hz
    let mut at = PitchLockNode::default();

    at.set_parameter("speed", harness.create_control(1.0)); // Fast correction
    at.set_parameter("amount", harness.create_control(1.0)); // Full correction
    at.set_parameter("mix", harness.create_control(1.0)); // Full wet

    // Generate a 450Hz sine wave (slightly sharp A4)
    let frames = 44_100; // 1 second
    let freq = 450.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / 44_100.0).sin())
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut at, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count zero crossings in the output
    let channels = 1;
    let mut crossings = 0u32;
    // Skip first 10_000 frames to let the detector and smoother settle
    let start = 10_000;
    let end = frames - 1000;
    for i in (start + 1)..end {
        let prev = data[(i - 1) * channels];
        let curr = data[i * channels];
        if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
            crossings += 1;
        }
    }

    let measured_duration = (end - start) as f32 / 44_100.0;
    let measured_freq = crossings as f32 / (2.0 * measured_duration);

    // Expected: 440Hz (nearest note to 450Hz)
    let expected = 440.0;

    // Allow some tolerance because the pitch shifter is approximate
    assert!(
        measured_freq > expected * 0.9 && measured_freq < expected * 1.1,
        "Expected ~{expected}Hz, measured ~{measured_freq}Hz ({crossings} crossings in {measured_duration}s)"
    );
}
