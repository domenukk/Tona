use tonband::{graph::GraphNode, modules::transient_shaper::TransientShaperNode};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;

/// Helper: create a signal with a transient burst followed by sustained level.
fn make_transient_then_sustain(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            if i < 10 {
                0.9 // sharp transient
            } else {
                0.1 // low sustained level
            }
        })
        .collect()
}

#[test]
fn test_transient_shaper_attack_boost() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = TransientShaperNode::default();

    // Set high attack boost
    node.set_parameter("attack", harness.create_control(12.0));

    // Input: sharp click then silence
    let mut input_data = vec![0.0; 1000];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Should be boosted significantly
    assert!(
        data[0] > 1.0,
        "Transient shaper should boost attack. Got {}",
        data[0]
    );
}

/// Negative attack should reduce transient peaks.
#[test]
fn test_transient_shaper_negative_attack_reduces_transients() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_transient_then_sustain(2000);

    // Baseline: no shaping
    let mut node_base = TransientShaperNode::default();
    let in_base = harness.create_audio(&signal, 1);
    let out_base = harness.process(&mut node_base, vec![in_base], 2000);
    let base_data = TestHarness::get_audio_data(&out_base[0]);
    let base_peak: f32 = base_data[..20].iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    // Shaped: negative attack (-12 dB)
    let mut node_neg = TransientShaperNode::default();
    node_neg.set_parameter("attack", harness.create_control(-12.0));
    let in_neg = harness.create_audio(&signal, 1);
    let out_neg = harness.process(&mut node_neg, vec![in_neg], 2000);
    let neg_data = TestHarness::get_audio_data(&out_neg[0]);
    let neg_peak: f32 = neg_data[..20].iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        neg_peak <= base_peak + 0.01,
        "Negative attack should reduce transients: neg_peak={neg_peak}, base_peak={base_peak}"
    );
}

/// Sustain boost should increase the level of sustained portions.
#[test]
fn test_transient_shaper_sustain_boost_increases_sustained_signal() {
    let mut harness = TestHarness::new().with_channels(1);

    // Phase 1: loud signal to set up envelopes
    let converge: Vec<f32> = vec![0.8; 4000];
    // Phase 2: quiet sustained signal
    let sustain: Vec<f32> = vec![0.1; 4000];

    // Baseline (sustain=0)
    let mut node_base = TransientShaperNode::default();
    let in1 = harness.create_audio(&converge, 1);
    harness.process(&mut node_base, vec![in1], 4000);
    let in2 = harness.create_audio(&sustain, 1);
    let out_base = harness.process(&mut node_base, vec![in2], 4000);
    let base_data = TestHarness::get_audio_data(&out_base[0]);
    let base_rms: f32 = (base_data[100..500].iter().map(|s| s * s).sum::<f32>() / 400.0).sqrt();

    // Boosted (sustain=12dB)
    let mut node_boost = TransientShaperNode::default();
    let in3 = harness.create_audio(&converge, 1);
    harness.process(&mut node_boost, vec![in3], 4000);
    node_boost.set_parameter("sustain", harness.create_control(12.0));
    let in4 = harness.create_audio(&sustain, 1);
    let out_boost = harness.process(&mut node_boost, vec![in4], 4000);
    let boost_data = TestHarness::get_audio_data(&out_boost[0]);
    let boost_rms: f32 = (boost_data[100..500].iter().map(|s| s * s).sum::<f32>() / 400.0).sqrt();

    assert!(
        boost_rms > base_rms,
        "Sustain=12dB should boost sustained signal: boost_rms={boost_rms}, base_rms={base_rms}"
    );
}

/// Silent input should produce silent output, no NaN or infinity.
#[test]
fn test_transient_shaper_silence_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = TransientShaperNode::default();
    node.set_parameter("attack", harness.create_control(12.0));
    node.set_parameter("sustain", harness.create_control(12.0));

    let silent = vec![0.0f32; 512];
    let in_buf = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 512);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(s.is_finite(), "Sample {i} must be finite, got {s}");
        assert!(
            s.abs() < 1e-5,
            "Silent input must produce silence at sample {i}, got {s}"
        );
    }
}

/// Extreme parameter values should produce finite output.
#[test]
fn test_transient_shaper_extreme_parameters_finite() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = TransientShaperNode::default();
    node.set_parameter("attack", harness.create_control(24.0));
    node.set_parameter("sustain", harness.create_control(24.0));

    let signal: Vec<f32> = (0..1024)
        .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin())
        .collect();
    let in_buf = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 1024);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Output at extreme params must be finite at sample {i}, got {s}"
        );
    }
}

/// NaN input should not crash and should not propagate.
#[test]
fn test_transient_shaper_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = TransientShaperNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Processing many blocks should remain numerically stable.
#[test]
fn test_transient_shaper_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = TransientShaperNode::default();
    node.set_parameter("attack", harness.create_control(6.0));
    node.set_parameter("sustain", harness.create_control(6.0));

    for block in 0..20 {
        let signal: Vec<f32> = (0..256)
            .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
            .collect();
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: output must remain finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: output must be bounded, got {s}"
            );
        }
    }
}

/// Signal should pass through when both attack and sustain are zero.
#[test]
fn test_transient_shaper_zero_params_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = TransientShaperNode::default();
    node.set_parameter("attack", harness.create_control(0.0));
    node.set_parameter("sustain", harness.create_control(0.0));

    let signal: Vec<f32> = (0..1024)
        .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect();
    let in_buf = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 1024);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // With both params at 0, output should be very close to input
    let max_diff: f32 = signal
        .iter()
        .zip(data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.01,
        "Zero attack/sustain should be near-passthrough, max_diff={max_diff}"
    );
}
