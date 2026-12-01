use tonband::{graph::GraphNode, modules::waveguide::WaveguideNode};

use crate::harness::TestHarness;

#[test]
fn test_waveguide_impulse_produces_sound() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = WaveguideNode::default();

    node.set_parameter("freq", harness.create_control(100.0));
    node.set_parameter("feedback", harness.create_control(0.99));

    // Impulse excitation
    let mut input_data = vec![0.0; 1000];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![input_buf], 1000);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Higher feedback should produce longer sustain (more tail energy).
#[test]
fn test_waveguide_feedback_affects_sustain() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 4000;

    let measure_tail = |harness: &mut TestHarness, feedback: f32| -> f32 {
        let mut node = WaveguideNode::default();
        node.set_parameter("freq", harness.create_control(200.0));
        node.set_parameter("feedback", harness.create_control(feedback));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        let tail_start = frames * 3 / 4;
        let rms: f32 = (data[tail_start..].iter().map(|s| s * s).sum::<f32>()
            / (frames - tail_start) as f32)
            .sqrt();
        rms
    };

    let low_fb = measure_tail(&mut harness, 0.5);
    let high_fb = measure_tail(&mut harness, 0.99);

    assert!(
        high_fb >= low_fb,
        "Higher feedback should sustain longer: high_fb={high_fb}, low_fb={low_fb}"
    );
}

/// Damping should affect the spectral content (darker with more damping).
#[test]
fn test_waveguide_damping_changes_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 2000;

    let process_with_damping = |harness: &mut TestHarness, damping: f32| -> Vec<f32> {
        let mut node = WaveguideNode::default();
        node.set_parameter("freq", harness.create_control(200.0));
        node.set_parameter("feedback", harness.create_control(0.99));
        node.set_parameter("damping", harness.create_control(damping));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_bright = process_with_damping(&mut harness, 0.0);
    let out_damp = process_with_damping(&mut harness, 0.9);

    let diff: f32 = out_bright
        .iter()
        .zip(out_damp.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_bright.len() as f32;
    assert!(
        diff > 0.0001,
        "Different damping should produce different output, avg_diff={diff}"
    );
}

/// Different frequencies should produce different periodicities.
#[test]
fn test_waveguide_frequency_affects_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 2000;

    let process_with_freq = |harness: &mut TestHarness, freq: f32| -> Vec<f32> {
        let mut node = WaveguideNode::default();
        node.set_parameter("freq", harness.create_control(freq));
        node.set_parameter("feedback", harness.create_control(0.99));

        let mut input_data = vec![0.0f32; frames];
        input_data[0] = 1.0;

        let in_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut node, vec![in_buf], frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_low = process_with_freq(&mut harness, 100.0);
    let out_high = process_with_freq(&mut harness, 1000.0);

    let diff: f32 = out_low
        .iter()
        .zip(out_high.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_low.len() as f32;
    assert!(
        diff > 0.001,
        "Different frequencies should produce different output, avg_diff={diff}"
    );
}

/// Zero feedback should produce quick decay.
#[test]
fn test_waveguide_zero_feedback_quick_decay() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = WaveguideNode::default();
    node.set_parameter("freq", harness.create_control(200.0));
    node.set_parameter("feedback", harness.create_control(0.0));

    let mut input_data = vec![0.0f32; 2000];
    input_data[0] = 1.0;

    let in_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 2000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Tail should be very quiet with zero feedback
    let tail_rms: f32 = (data[1000..].iter().map(|s| s * s).sum::<f32>() / 1000.0).sqrt();
    assert!(
        tail_rms < 0.01,
        "Zero feedback tail should be near-silent, tail_rms={tail_rms}"
    );
}

/// Silent input should produce silence.
#[test]
fn test_waveguide_silence_passthrough() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = WaveguideNode::default();

    let silent = vec![0.0f32; 512];
    let in_buf = harness.create_audio(&silent, 1);
    let outputs = harness.process(&mut node, vec![in_buf], 512);
    assert!(TestHarness::is_silent(&outputs[0]));
}

/// NaN input should not crash.
#[test]
fn test_waveguide_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WaveguideNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}

/// Multi-block stability: waveguide should not blow up.
#[test]
fn test_waveguide_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = WaveguideNode::default();
    node.set_parameter("freq", harness.create_control(200.0));
    node.set_parameter("feedback", harness.create_control(0.99));

    let mut first_block = vec![0.0f32; 256];
    first_block[0] = 1.0;
    let in_buf = harness.create_audio(&first_block, 1);
    harness.process(&mut node, vec![in_buf], 256);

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
                s.abs() < 10.0,
                "Block {block}: output must be bounded, got {s}"
            );
        }
    }
}
