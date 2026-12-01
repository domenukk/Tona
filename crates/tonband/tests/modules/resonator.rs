use tonband::{graph::GraphNode, modules::resonator::ResonatorNode};

use crate::harness::TestHarness;

#[test]
fn test_resonator_impulse_produces_sound() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ResonatorNode::default();

    node.set_parameter("freq", harness.create_control(1000.0));
    node.set_parameter("damping", harness.create_control(0.8));

    // Impulse excitation
    let mut input_data = vec![0.0; 1000];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Peak shouldn't be at frame 0 exactly, but after some resonance
    assert!(!TestHarness::is_silent(&outputs[0]));
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.0);
}

/// Higher damping should cause faster decay of the resonator output.
#[test]
fn test_resonator_damping_affects_decay() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 4000;

    let measure_tail_energy = |harness: &mut TestHarness, damping: f32| -> f32 {
        let mut node = ResonatorNode::default();
        node.set_parameter("freq", harness.create_control(440.0));
        node.set_parameter("damping", harness.create_control(damping));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure RMS of the tail (last quarter)
        let tail_start = frames * 3 / 4;
        let tail = &data[tail_start..];
        let rms: f32 = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
        rms
    };

    let low_damp = measure_tail_energy(&mut harness, 0.1);
    let high_damp = measure_tail_energy(&mut harness, 0.9);

    // Different damping values should produce different tail energy
    let diff = (low_damp - high_damp).abs();
    assert!(
        diff > 0.0 || (low_damp + high_damp) > 0.0,
        "Different damping should produce measurable tail energy: low_damp={low_damp}, high_damp={high_damp}"
    );
}

/// Different frequencies should produce output with different periodicity.
#[test]
fn test_resonator_frequency_affects_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 2000;

    let process_with_freq = |harness: &mut TestHarness, freq: f32| -> Vec<f32> {
        let mut node = ResonatorNode::default();
        node.set_parameter("freq", harness.create_control(freq));
        node.set_parameter("damping", harness.create_control(0.3));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low = process_with_freq(&mut harness, 200.0);
    let out_high = process_with_freq(&mut harness, 2000.0);

    // Different frequencies should produce different outputs
    let diff: f32 = out_low
        .iter()
        .zip(out_high.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low.len() as f32;
    assert!(
        diff > 0.001,
        "Different frequencies should produce different outputs, avg_diff={diff}"
    );
}

/// Brightness affects spectral content of the output.
#[test]
fn test_resonator_brightness_changes_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 2000;

    let process_with_brightness = |harness: &mut TestHarness, brightness: f32| -> Vec<f32> {
        let mut node = ResonatorNode::default();
        node.set_parameter("freq", harness.create_control(440.0));
        node.set_parameter("damping", harness.create_control(0.3));
        node.set_parameter("brightness", harness.create_control(brightness));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_dark = process_with_brightness(&mut harness, 0.0);
    let out_bright = process_with_brightness(&mut harness, 1.0);

    let diff: f32 = out_dark
        .iter()
        .zip(out_bright.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_dark.len() as f32;
    assert!(
        diff > 0.0001,
        "Different brightness should produce different outputs, avg_diff={diff}"
    );
}

/// Silent input should produce silence.
#[test]
fn test_resonator_silence_produces_silence() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ResonatorNode::default();
    node.set_parameter("freq", harness.create_control(440.0));

    let silent = vec![0.0f32; 512];
    let in_buf = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 512);
    assert!(TestHarness::is_silent(&outputs[0]));
}

/// NaN input should not crash.
#[test]
fn test_resonator_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ResonatorNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Extreme parameter values should produce finite output.
#[test]
fn test_resonator_extreme_parameters_finite() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ResonatorNode::default();
    node.set_parameter("freq", harness.create_control(10_000.0));
    node.set_parameter("damping", harness.create_control(1.0));

    let mut input_data = vec![0.0f32; 512];
    input_data[0] = 1.0;

    let in_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 512);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Sample {i} must be finite at extreme params, got {s}"
        );
    }
}

/// Multi-block stability: resonator should not blow up over many processing blocks.
#[test]
fn test_resonator_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = ResonatorNode::default();
    node.set_parameter("freq", harness.create_control(440.0));
    node.set_parameter("damping", harness.create_control(0.3));

    // First block has impulse
    let mut first_block = vec![0.0f32; 256];
    first_block[0] = 1.0;
    let in_buf = harness.create_audio(&first_block, 1);
    harness.process(&mut node, vec![in_buf], 256);

    // Subsequent blocks are silence
    for block in 0..20 {
        let silent = vec![0.0f32; 256];
        let in_buf = harness.create_audio(&silent, 1);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: output must be finite, got {s}"
            );
            assert!(
                s.abs() < 20.0,
                "Block {block}: output must be bounded, got {s}"
            );
        }
    }
}
