use tonband::{graph::GraphNode, modules::envelope_follower::EnvelopeFollowerNode};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_envelope_follower() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = EnvelopeFollowerNode::default();

    // Set short attack and release for testing
    node.set_parameter("attack", harness.create_control(0.005)); // 5ms
    node.set_parameter("release", harness.create_control(0.01)); // 10ms

    // Input: 500 samples of 0.0, then 500 samples of 1.0, then 1000 samples of 0.0
    let mut input_data = vec![0.0; 2000];
    input_data[500..1000].fill(1.0);
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut node, vec![input_buf], 2000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check that it rises
    let max_during_signal = data[500..1000].iter().fold(0.0f32, |a, &b| a.max(b));
    assert!(max_during_signal > 0.5, "Envelope should rise towards 1.0");

    // Check that it falls after signal ends
    let last_val = *data.last().unwrap();
    assert!(
        last_val < 0.2,
        "Envelope should fall towards 0.0 after signal ends, got {last_val}"
    );
}

// ── Edge case tests ──────────────────────────────────────────────────

#[test]
fn test_envelope_follower_silent_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut node = EnvelopeFollowerNode::default();
    node.set_parameter("attack", harness.create_control(0.01));
    node.set_parameter("release", harness.create_control(0.05));

    let silent = vec![0.0f32; 1024];
    let input_buf = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![input_buf], 1024);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_val = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val < 0.01,
        "Silent input should produce near-zero envelope, got max={max_val}"
    );
}

#[test]
fn test_envelope_follower_attack_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Fast attack — should track quickly
    let mut node_fast = EnvelopeFollowerNode::default();
    node_fast.set_parameter("attack", harness.create_control(0.001)); // 1ms
    node_fast.set_parameter("release", harness.create_control(1.0));

    let signal = vec![0.8f32; 512];
    let input_buf = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node_fast, vec![input_buf], 512);
    let data_fast = TestHarness::get_audio_data(&outputs[0]);

    // Slow attack — should lag behind
    let mut node_slow = EnvelopeFollowerNode::default();
    node_slow.set_parameter("attack", harness.create_control(0.5)); // 500ms
    node_slow.set_parameter("release", harness.create_control(1.0));

    let input_buf2 = harness.create_audio(&signal, 1);
    let outputs2 = harness.process(&mut node_slow, vec![input_buf2], 512);
    let data_slow = TestHarness::get_audio_data(&outputs2[0]);

    // At a midpoint, the fast follower should be closer to the target than the slow one
    let mid_idx = 256;
    let fast_val = data_fast[mid_idx];
    let slow_val = data_slow[mid_idx];
    assert!(
        fast_val > slow_val,
        "Fast attack should reach higher level sooner: fast={fast_val}, slow={slow_val}"
    );
}

#[test]
fn test_envelope_follower_release_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Phase 1: drive the follower up
    let mut node = EnvelopeFollowerNode::default();
    node.set_parameter("attack", harness.create_control(0.001));
    node.set_parameter("release", harness.create_control(0.01)); // fast release

    let loud = vec![0.9f32; 1024];
    let buf = harness.create_audio(&loud, 1);
    let phase1_outputs = harness.process(&mut node, vec![buf], 1024);
    // Verify phase 1 output is valid before testing release
    let phase1_data = TestHarness::get_audio_data(&phase1_outputs[0]);
    let phase1_max = phase1_data.iter().fold(0.0f32, |a, &b| a.max(b));
    assert!(
        phase1_max > 0.1,
        "Phase 1 should drive the envelope up, got max={phase1_max}"
    );

    // Phase 2: signal drops to zero
    let silent = vec![0.0f32; 2048];
    let buf2 = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![buf2], 2048);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Should decay over time
    let early_val = data[100];
    let late_val = data[1500];
    assert!(
        late_val < early_val,
        "Envelope should decay over time: early={early_val}, late={late_val}"
    );
    assert!(
        late_val < 0.1,
        "Fast release should bring envelope near zero, got {late_val}"
    );
}

#[test]
fn test_envelope_follower_output_bounded() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut node = EnvelopeFollowerNode::default();
    node.set_parameter("attack", harness.create_control(0.001));
    node.set_parameter("release", harness.create_control(0.001));

    // Very loud input — output should still be bounded
    let loud = vec![5.0f32; 512];
    let buf = harness.create_audio(&loud, 1);
    let outputs = harness.process(&mut node, vec![buf], 512);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for &s in &data {
        assert!(s.is_finite(), "Output must be finite, got {s}");
    }
}

#[test]
fn test_envelope_follower_stereo() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = EnvelopeFollowerNode::default();
    node.set_parameter("attack", harness.create_control(0.001));
    node.set_parameter("release", harness.create_control(0.1));

    // Left loud, right silent
    let frames = 512;
    let mut input = vec![0.0f32; frames * 2];
    for i in 0..frames {
        input[i * 2] = 0.8; // Left
        // Right stays 0
    }

    let buf = harness.create_audio(&input, 2);
    let outputs = harness.process(&mut node, vec![buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // The follower takes max across channels, so both channels should show signal
    let left_max = data.iter().step_by(2).fold(0.0f32, |a, &b| a.max(b));
    let right_max = data
        .iter()
        .skip(1)
        .step_by(2)
        .fold(0.0f32, |a, &b| a.max(b));

    // Both channels should show the envelope (follower writes same level to all channels)
    assert!(
        left_max > 0.1,
        "Left channel envelope should be non-zero, got {left_max}"
    );
    assert!(
        right_max > 0.1,
        "Right channel envelope should equal left (max-based), got {right_max}"
    );
}

#[test]
fn test_envelope_follower_multi_block_stability() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut node = EnvelopeFollowerNode::default();
    node.set_parameter("attack", harness.create_control(0.005));
    node.set_parameter("release", harness.create_control(0.05));

    for block in 0..20 {
        let amplitude = if block % 2 == 0 { 0.8 } else { 0.0 };
        let signal = vec![amplitude; 512];
        let buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![buf], 512);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Output must be finite at block {block}, got {s}"
            );
            assert!(
                s >= -0.01,
                "Envelope should not go negative at block {block}, got {s}"
            );
        }
    }
}
