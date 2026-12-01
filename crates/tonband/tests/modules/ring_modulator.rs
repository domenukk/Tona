use tonband::{
    graph::{DataValue, GraphNode},
    modules::ring_modulator::RingModulatorNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;
const TEST_FREQ: f32 = 440.0;

fn make_stereo_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect()
}

#[test]
fn test_ring_mod_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();
    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_ring_mod_frequency_changes_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_freq = |harness: &mut TestHarness, freq: f32| -> Vec<f32> {
        let mut node = RingModulatorNode::default();
        node.set_parameter("frequency", DataValue::Control(freq));
        node.set_parameter("mix", DataValue::Control(1.0));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_lo = process_with_freq(&mut harness, 100.0);
    let out_hi = process_with_freq(&mut harness, 1000.0);

    let diff: f32 = out_lo
        .iter()
        .zip(out_hi.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_lo.len() as f32;
    assert!(
        diff > 0.001,
        "Different ring mod frequencies should produce different output, avg diff={diff}"
    );
}

/// Mix parameter should affect the wet/dry blend.
#[test]
fn test_ring_mod_mix_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_mix = |harness: &mut TestHarness, mix: f32| -> Vec<f32> {
        let mut node = RingModulatorNode::default();
        node.set_parameter("mix", DataValue::Control(mix));
        node.set_parameter("frequency", DataValue::Control(500.0));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_dry = process_with_mix(&mut harness, 0.0);
    let out_wet = process_with_mix(&mut harness, 1.0);

    let diff: f32 = out_dry
        .iter()
        .zip(out_wet.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_dry.len() as f32;
    assert!(
        diff > 0.001,
        "Mix should produce different dry/wet output, avg_diff={diff}"
    );
}

/// Zero mix (dry) should pass audio through mostly unchanged.
#[test]
fn test_ring_mod_zero_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();
    node.set_parameter("mix", DataValue::Control(0.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // With 0 mix, output should be close to the input
    let max_diff: f32 = signal
        .iter()
        .zip(data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.1,
        "Zero mix should be near-passthrough, max_diff={max_diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_ring_mod_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));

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
fn test_ring_mod_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();
    node.set_parameter("frequency", DataValue::Control(500.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    for block in 0..20 {
        let signal = make_stereo_sine(256);
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: ring mod output must be finite, got {s}"
            );
            assert!(
                s.abs() < 10.0,
                "Block {block}: ring mod output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_ring_mod_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Output should be finite and bounded.
#[test]
fn test_ring_mod_output_finite() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = RingModulatorNode::default();
    node.set_parameter("frequency", DataValue::Control(1000.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Ring mod output must be finite at {i}, got {s}"
        );
    }
}
