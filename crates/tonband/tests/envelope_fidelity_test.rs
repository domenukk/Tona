#![cfg(feature = "all_modules")]

mod harness;

use tonband::{
    graph::{DataValue, GraphNode},
    modules::envelope::EnvelopeNode,
};

#[test]
fn test_envelope_adsr_curve() {
    let mut harness = harness::TestHarness::new()
        .with_sample_rate(100.0)
        .with_channels(1);
    let mut node = EnvelopeNode::default();

    node.set_parameter("attack", DataValue::Control(0.1)); // 0.1 seconds attack
    node.set_parameter("decay", DataValue::Control(0.2)); // 0.2 seconds decay
    node.set_parameter("sustain", DataValue::Control(0.5));
    node.set_parameter("release", DataValue::Control(0.1)); // 0.1 seconds release

    // 1. Attack phase (10 samples = 0.1s at 100Hz)
    let outputs = harness.process(&mut node, vec![DataValue::Control(1.0)], 10);
    let attack_audio = harness::TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(attack_audio.len(), 10);

    // Attack should be monotonically increasing
    for i in 1..attack_audio.len() {
        assert!(
            attack_audio[i] >= attack_audio[i - 1],
            "Attack should be monotonically increasing: sample {} ({}) < sample {} ({})",
            i,
            attack_audio[i],
            i - 1,
            attack_audio[i - 1]
        );
    }
    // First sample should be > 0 (envelope has started)
    assert!(
        attack_audio[0] > 0.0,
        "Attack should start rising immediately, got {}",
        attack_audio[0]
    );
    // Last attack sample should be close to 1.0 (exponential approaches target)
    assert!(
        attack_audio[9] > 0.8,
        "Attack should reach near 1.0 after full attack time, got {}",
        attack_audio[9]
    );

    // 2. Decay phase (20 samples = 0.2s at 100Hz)
    let outputs = harness.process(&mut node, vec![DataValue::Control(1.0)], 20);
    let decay_audio = harness::TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(decay_audio.len(), 20);

    // Decay should be monotonically decreasing (from ~1.0 toward sustain 0.5)
    for i in 1..10 {
        assert!(
            decay_audio[i] <= decay_audio[i - 1] + 1e-4,
            "Decay should be decreasing: sample {} ({}) > sample {} ({})",
            i,
            decay_audio[i],
            i - 1,
            decay_audio[i - 1]
        );
    }
    // Later samples should be near sustain level
    for (i, item) in decay_audio.iter().enumerate().take(20).skip(15) {
        assert!(
            (*item - 0.5).abs() < 0.1,
            "Late decay sample {} should be near sustain 0.5, got {}",
            i,
            *item
        );
    }

    // 3. Sustain phase (10 samples)
    let outputs = harness.process(&mut node, vec![DataValue::Control(1.0)], 10);
    let sustain_audio = harness::TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(sustain_audio.len(), 10);
    for (i, item) in sustain_audio.iter().enumerate().take(10) {
        assert!(
            (*item - 0.5).abs() < 0.05,
            "Sustain phase sample {} should be near 0.5, got {}",
            i,
            *item
        );
    }

    // 4. Release phase (10 samples = 0.1s)
    let outputs = harness.process(&mut node, vec![DataValue::Control(0.0)], 10);
    let release_audio = harness::TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(release_audio.len(), 10);

    // Release should be monotonically decreasing toward 0
    for i in 1..release_audio.len() {
        assert!(
            release_audio[i] <= release_audio[i - 1] + 1e-4,
            "Release should be decreasing: sample {} ({}) > sample {} ({})",
            i,
            release_audio[i],
            i - 1,
            release_audio[i - 1]
        );
    }
    // Last release sample should be near 0
    assert!(
        release_audio[9] < 0.1,
        "Release should reach near 0, got {}",
        release_audio[9]
    );

    // 5. Idle phase (10 samples)
    let outputs = harness.process(&mut node, vec![DataValue::Control(0.0)], 10);
    let idle_audio = harness::TestHarness::get_audio_data(&outputs[0]);
    for (i, item) in idle_audio.iter().enumerate().take(10) {
        assert!(
            (*item).abs() < 0.01,
            "Idle phase sample {} should be near 0.0, got {}",
            i,
            *item
        );
    }
}
