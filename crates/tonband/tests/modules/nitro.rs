use tonband::{graph::GraphNode, modules::nitro::NitroNode};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 1024;

fn make_sine(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5)
        .collect()
}

#[test]
fn test_nitro_instantiation() {
    let node = NitroNode::default();
    assert_eq!(node.definition().name, "Nitro");
}

#[test]
fn test_nitro_passes_audio() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NitroNode::default();

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Cutoff1 should affect filtering.
#[test]
fn test_nitro_cutoff1_affects_filtering() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES);

    let process_with_cutoff = |harness: &mut TestHarness, cutoff: f32| -> Vec<f32> {
        let mut node = NitroNode::default();
        node.set_parameter("cutoff1", harness.create_control(cutoff));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low = process_with_cutoff(&mut harness, 200.0);
    let out_high = process_with_cutoff(&mut harness, 10_000.0);

    let diff: f32 = out_low
        .iter()
        .zip(out_high.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low.len() as f32;
    assert!(
        diff > 0.001,
        "Different cutoff1 should produce different output, avg_diff={diff}"
    );
}

/// Different filter types should produce different output.
#[test]
fn test_nitro_type_changes_character() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES);

    let process_with_type = |harness: &mut TestHarness, filter_type: f32| -> Vec<f32> {
        let mut node = NitroNode::default();
        node.set_parameter("type1", harness.create_control(filter_type));
        node.set_parameter("cutoff1", harness.create_control(500.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_lp = process_with_type(&mut harness, 0.0); // Lowpass
    let out_hp = process_with_type(&mut harness, 1.0); // Highpass

    let diff: f32 = out_lp
        .iter()
        .zip(out_hp.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_lp.len() as f32;
    assert!(
        diff > 0.001,
        "Different filter types should produce different output, avg_diff={diff}"
    );
}

/// Resonance should affect the filter response.
#[test]
fn test_nitro_resonance_changes_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal = make_sine(FRAMES);

    let process_with_res = |harness: &mut TestHarness, res: f32| -> Vec<f32> {
        let mut node = NitroNode::default();
        node.set_parameter("res1", harness.create_control(res));
        node.set_parameter("cutoff1", harness.create_control(500.0));
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low_res = process_with_res(&mut harness, 0.01);
    let out_high_res = process_with_res(&mut harness, 0.99);

    let diff: f32 = out_low_res
        .iter()
        .zip(out_high_res.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low_res.len() as f32;
    assert!(
        diff > 0.001,
        "Different resonance should produce different output, avg_diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_nitro_silent_input() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NitroNode::default();

    let silent = vec![0.0f32; FRAMES];
    let in_buf = harness.create_audio(&silent, 1);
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
fn test_nitro_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NitroNode::default();
    node.set_parameter("res1", harness.create_control(0.9));

    for block in 0..20 {
        let signal = make_sine(256);
        let in_buf = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: nitro output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: nitro output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_nitro_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = NitroNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Output should be finite at extreme settings.
#[test]
fn test_nitro_extreme_parameters_finite() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NitroNode::default();
    node.set_parameter("cutoff1", harness.create_control(20_000.0));
    node.set_parameter("res1", harness.create_control(0.99));
    node.set_parameter("cutoff2", harness.create_control(20.0));
    node.set_parameter("res2", harness.create_control(0.99));

    let signal = make_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Extreme nitro output must be finite at {i}, got {s}"
        );
    }
}
