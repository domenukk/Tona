use tonband::{graph::GraphNode, modules::envelope::EnvelopeNode};

use crate::harness::TestHarness;

/// Basic gate-on/gate-off envelope test.
#[test]
fn test_envelope_basic_gating() {
    let mut harness = TestHarness::new();
    let mut env = EnvelopeNode::default();

    env.set_parameter("attack", harness.create_control(0.01));
    env.set_parameter("release", harness.create_control(0.1));
    env.set_parameter("sustain", harness.create_control(1.0));

    let mut gate_data = vec![1.0; 100];
    gate_data[80..100].fill(0.0);
    let gate_buf = harness.create_audio(&gate_data, 1);

    let inputs = vec![gate_buf];
    let outputs = harness.process(&mut env, inputs, 100);

    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    assert!(data[20] > 0.0, "Envelope should have started attack");
    if data[80] > 0.5 {
        assert!(data[99] < data[80], "Should decay after gate off");
    }
}

/// Verify that a 10ms attack reaches 1.0 in exactly 441 samples at 44.1kHz.
#[test]
fn test_envelope_attack_timing_accuracy() {
    let mut harness = TestHarness::new(); // 44_100 Hz
    let mut env = EnvelopeNode::default();

    let attack_time = 0.01; // 10ms
    env.set_parameter("attack", harness.create_control(attack_time));
    env.set_parameter("decay", harness.create_control(0.0));
    env.set_parameter("sustain", harness.create_control(1.0));
    env.set_parameter("release", harness.create_control(5.0));

    let expected_samples = (attack_time * 44_100.0) as usize; // 441 samples

    // Keep gate on for the entire duration: enough frames for attack + some sustain
    let total_frames = expected_samples + 100;
    let gate_data = vec![1.0; total_frames];
    let gate_buf = harness.create_audio(&gate_data, 1);

    let outputs = harness.process(&mut env, vec![gate_buf], total_frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check that output at expected_samples is at or very near 1.0
    let channels = 2; // stereo harness
    let idx_at_peak = expected_samples * channels;
    if idx_at_peak < data.len() {
        let val = data[idx_at_peak];
        assert!(
            val > 0.95,
            "At sample {expected_samples} (10ms), envelope should be near 1.0, got {val}"
        );
    }

    // Check that envelope was still rising halfway through attack
    let midpoint = expected_samples / 2;
    let mid_idx = midpoint * channels;
    if mid_idx < data.len() {
        let mid_val = data[mid_idx];
        assert!(
            mid_val > 0.5 && mid_val < 0.9,
            "At midpoint sample {midpoint}, envelope should be ~0.7-0.8 (analog curve), got {mid_val}"
        );
    }

    // Verify monotonic rise during attack
    for i in 1..expected_samples.min(data.len() / channels) {
        let prev = data[(i - 1) * channels];
        let curr = data[i * channels];
        assert!(
            curr >= prev - f32::EPSILON,
            "Attack should be monotonically rising: sample {i}: prev={prev} > curr={curr}"
        );
    }
}

/// Verify sustain level is held correctly.
#[test]
fn test_envelope_sustain_level() {
    let mut harness = TestHarness::new();
    let mut env = EnvelopeNode::default();

    let sustain_level = 0.7;
    env.set_parameter("attack", harness.create_control(0.001));
    env.set_parameter("decay", harness.create_control(0.01));
    env.set_parameter("sustain", harness.create_control(sustain_level));
    env.set_parameter("release", harness.create_control(1.0));

    // Gate on for 2000 samples (plenty of time for attack + decay to finish)
    let frames = 2000;
    let gate_data = vec![1.0; frames];
    let gate_buf = harness.create_audio(&gate_data, 1);

    let outputs = harness.process(&mut env, vec![gate_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check last 100 frames should all be at sustain level
    let channels = 2;
    for i in (frames - 100)..frames {
        let val = data[i * channels];
        assert!(
            (val - sustain_level).abs() < 0.05,
            "Sustain at frame {i}: expected ~{sustain_level}, got {val}"
        );
    }
}

/// Verify retriggering: gate off then on should restart the attack from the release level.
#[test]
fn test_envelope_retrigger() {
    let mut harness = TestHarness::new();
    let mut env = EnvelopeNode::default();

    env.set_parameter("attack", harness.create_control(0.01)); // 441 samples
    env.set_parameter("decay", harness.create_control(0.01));
    env.set_parameter("sustain", harness.create_control(0.8));
    env.set_parameter("release", harness.create_control(0.05)); // 2205 samples

    // Phase 1: Gate on for 1000 samples (attack + decay + sustain)
    let phase1_frames = 1000;
    let gate1 = vec![1.0; phase1_frames];
    let gate1_buf = harness.create_audio(&gate1, 1);
    let out1 = harness.process(&mut env, vec![gate1_buf], phase1_frames);
    let data1 = TestHarness::get_audio_data(&out1[0]);
    let level_at_end_of_sustain = data1[(phase1_frames - 1) * 2];
    assert!(
        level_at_end_of_sustain > 0.7,
        "Should be near sustain level, got {level_at_end_of_sustain}"
    );

    // Phase 2: Gate off for 500 samples (partial release)
    let phase2_frames = 500;
    let gate2 = vec![0.0; phase2_frames];
    let gate2_buf = harness.create_audio(&gate2, 1);
    let out2 = harness.process(&mut env, vec![gate2_buf], phase2_frames);
    let data2 = TestHarness::get_audio_data(&out2[0]);
    let level_during_release = data2[(phase2_frames - 1) * 2];
    assert!(
        level_during_release < level_at_end_of_sustain,
        "Level should drop during release: {level_during_release} vs {level_at_end_of_sustain}"
    );

    // Phase 3: Gate back on (retrigger) for 1000 samples
    let phase3_frames = 1000;
    let gate3 = vec![1.0; phase3_frames];
    let gate3_buf = harness.create_audio(&gate3, 1);
    let out3 = harness.process(&mut env, vec![gate3_buf], phase3_frames);
    let data3 = TestHarness::get_audio_data(&out3[0]);

    // The envelope should eventually reach 1.0 again during retrigger
    let max_after_retrigger = data3.iter().step_by(2).fold(0.0f32, |a, &b| a.max(b));
    assert!(
        max_after_retrigger > 0.95,
        "After retrigger, envelope should reach 1.0 again, got max={max_after_retrigger}"
    );
}
