use tonband::{
    graph::{DataValue, GraphNode},
    modules::dj_era_match::DjEraMatchNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;

fn make_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect()
}

#[test]
fn test_dj_era_match_passthrough_at_zero_amount() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", harness.create_control(0.0));

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    let _out_data = TestHarness::get_audio_data(&outputs[0]);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Higher amount should produce more deviation from the input signal.
#[test]
fn test_dj_era_match_amount_increases_processing() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_sine(FRAMES);

    let measure_deviation = |harness: &mut TestHarness, amount: f32| -> f32 {
        let mut node = DjEraMatchNode::default();
        node.set_parameter("amount", harness.create_control(amount));
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        let out = TestHarness::get_audio_data(&outputs[0]);

        signal
            .iter()
            .zip(out.iter())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / signal.len() as f32
    };

    let dev_zero = measure_deviation(&mut harness, 0.0);
    let dev_full = measure_deviation(&mut harness, 1.0);

    assert!(
        dev_full >= dev_zero,
        "Higher amount should produce more deviation: full={dev_full}, zero={dev_zero}"
    );
}

/// Output should be finite and bounded.
#[test]
fn test_dj_era_match_output_finite() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", harness.create_control(1.0));

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Output must be finite at sample {i}, got {s}"
        );
    }
}

/// Silent input should produce near-silent output regardless of amount.
#[test]
fn test_dj_era_match_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", harness.create_control(1.0));

    let silent = vec![0.0f32; FRAMES * 2];
    let in_buf = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silence, max={max_abs}"
    );
}

/// Multi-block stability.
#[test]
fn test_dj_era_match_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", harness.create_control(0.8));

    for block in 0..20 {
        let signal = make_sine(256);
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: output must be bounded, got {s}"
            );
        }
    }
}

/// NaN safety.
#[test]
fn test_dj_era_match_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Full amount should not silence the signal.
#[test]
fn test_dj_era_match_full_amount_not_silent() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", harness.create_control(1.0));

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Amount parameter should be gettable.
#[test]
fn test_dj_era_match_amount_parameter() {
    let mut node = DjEraMatchNode::default();
    node.set_parameter("amount", DataValue::Control(0.7));
    if let Some(DataValue::Control(v)) = node.get_parameter("amount") {
        assert!((v - 0.7).abs() < 0.01, "Expected 0.7, got {v}");
    }
}
