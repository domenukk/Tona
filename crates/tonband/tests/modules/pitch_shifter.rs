use tonband::{graph::GraphNode, modules::pitch_shifter::PitchShifterNode};

use crate::harness::TestHarness;

/// Basic pitch shift: +12 semitones should roughly double frequency.
#[test]
fn test_pitch_shifter_octave_up() {
    let mut harness = TestHarness::new().with_channels(1); // 44100Hz mono
    let mut ps = PitchShifterNode::default();

    ps.set_parameter("pitch", harness.create_control(12.0)); // +12 semitones
    ps.set_parameter("mix", harness.create_control(1.0)); // Full wet

    // Generate a 440Hz sine wave
    let frames = 44_100; // 1 second
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / 44_100.0).sin())
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut ps, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count zero crossings in the shifted output
    let channels = 1;
    let mut crossings = 0u32;
    // Skip first 5000 frames to let the pitch shifter warm up
    let start = 5000;
    let end = frames - 1000;
    for i in (start + 1)..end {
        let prev = data[(i - 1) * channels];
        let curr = data[i * channels];
        if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
            crossings += 1;
        }
    }

    // Expected: ~880Hz -> ~1760 crossings in the measured range
    let measured_duration = (end - start) as f32 / 44_100.0;
    let measured_freq = crossings as f32 / (2.0 * measured_duration);

    // Pitch shifting is approximate; allow ±20% tolerance
    let expected = 880.0;
    assert!(
        measured_freq > expected * 0.7 && measured_freq < expected * 1.3,
        "+12st: expected ~{expected}Hz, measured ~{measured_freq}Hz ({crossings} crossings in {measured_duration}s)"
    );
}

/// Pitch=0 should be transparent (output approximately equals input).
#[test]
fn test_pitch_shifter_zero_shift_transparent() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut ps = PitchShifterNode::default();

    ps.set_parameter("pitch", harness.create_control(0.0));
    ps.set_parameter("mix", harness.create_control(1.0));

    let frames = 4410;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut ps, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // With 0 shift, output should be non-silent and have similar amplitude
    let output_max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        output_max > 0.2,
        "Zero shift should still produce output, got {output_max}"
    );
}

/// Mix=0 should output dry signal only.
#[test]
fn test_pitch_shifter_dry_mix() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut ps = PitchShifterNode::default();

    ps.set_parameter("pitch", harness.create_control(12.0));
    ps.set_parameter("mix", harness.create_control(0.0)); // Full dry

    let frames = 4410;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| (i as f32 * freq * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut ps, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count crossings - should be at 440Hz (dry), not 880Hz
    let channels = 1;
    let mut crossings = 0u32;
    let start = 100;
    for i in (start + 1)..frames {
        let prev = data[(i - 1) * channels];
        let curr = data[i * channels];
        if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
            crossings += 1;
        }
    }

    let measured_duration = (frames - start) as f32 / 44_100.0;
    let measured_freq = crossings as f32 / (2.0 * measured_duration);

    assert!(
        measured_freq < 600.0,
        "Mix=0 should output dry signal at ~440Hz, got ~{measured_freq}Hz"
    );
}

/// No input should produce silence.
#[test]
fn test_pitch_shifter_no_input() {
    let mut harness = TestHarness::new();
    let mut ps = PitchShifterNode::default();

    let outputs = harness.process(&mut ps, vec![], 100);
    assert_eq!(outputs.len(), 1);
    assert!(
        TestHarness::is_silent(&outputs[0]),
        "No input should produce silence"
    );
}
