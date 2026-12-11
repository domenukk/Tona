use tonband::{graph::GraphNode, modules::dj_fx::DjFxNode};

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_dj_fx_passthrough_when_amount_zero() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjFxNode::default();
    node.set_parameter("amount", harness.create_control(0.0));
    node.set_parameter("mode", harness.create_control(0.0)); // Gater
    node.set_parameter("frequency", harness.create_control(1.0));

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert!(!TestHarness::is_silent(&outputs[0]));

    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff < 0.0001,
        "Expected transparent passthrough when amount=0.0"
    );
}

#[test]
fn test_dj_fx_gater_mutes_audio() {
    // DC signal spanning > 1 full 1/16-beat cycle at 120 BPM / 44.1 kHz (~1378 frames)
    const GATER_FRAMES: usize = 2048;

    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjFxNode::default();
    node.set_parameter("amount", harness.create_control(1.0)); // Full effect
    node.set_parameter("mode", harness.create_control(0.0)); // Gater
    node.set_parameter("frequency", harness.create_control(0.0625)); // Min cycle in beats (1/16 beat) so it mutes within 2048 frames

    let signal = vec![1.0; GATER_FRAMES * 2];
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], GATER_FRAMES);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    // Gater should partially mute: neither pure silence nor pure unity gain
    let sum: f32 = out_data.iter().map(|&s| s.abs()).sum();
    assert!(sum > 0.0, "Gater should not mute completely");
    assert!(
        sum < (GATER_FRAMES * 2) as f32,
        "Gater should mute partially"
    );
}

#[test]
fn test_dj_fx_beat_sync() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjFxNode::default();
    node.set_parameter("amount", harness.create_control(1.0)); // Full effect
    node.set_parameter("mode", harness.create_control(0.0)); // Gater
    node.set_parameter("frequency", harness.create_control(1.0)); // 1 beat

    harness.transport.playing = true;
    harness.transport.bpm = 120.0;

    // Test that when transport is exactly at the start of a beat (e.g. 0.0 or 1.0)
    // the gater is fully open (gate=1) so the DC signal passes through.
    harness.transport.bar_beat = 0.0;

    let signal = vec![1.0; FRAMES * 2];
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    // Since 128 frames at 120bpm is very small compared to 1 beat,
    // the whole block should be passed through.
    assert!(
        (out_data[0] - 1.0).abs() < 0.001,
        "Expected full signal at start of beat"
    );

    // Now advance transport to the second half of the beat (0.5 to 1.0)
    harness.transport.bar_beat = 0.6;

    let in_audio2 = harness.create_audio(&signal, 2);
    let outputs2 = harness.process(&mut node, vec![in_audio2], FRAMES);
    let out_data2 = TestHarness::get_audio_data(&outputs2[0]);

    // It should be muted because sample_phase >= 0.5
    assert!(
        (out_data2[0] - 0.0).abs() < 0.001,
        "Expected muted signal in second half of beat"
    );
}
