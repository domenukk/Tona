use tonband::modules::effects_processor::EffectsNode;

use crate::harness::TestHarness;

/// Basic test: distortion should boost signal.
#[test]
fn test_effects_distortion_boosts() {
    let mut harness = TestHarness::new();
    let mut effects = EffectsNode {
        drive: 0.5,
        ..EffectsNode::default()
    };

    let mut input_data = vec![0.0; 100];
    for (i, val) in input_data.iter_mut().enumerate() {
        *val = (i as f32 * 0.1).sin() * 0.1;
    }

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut effects, vec![input_buf], 100);
    let data = TestHarness::get_audio_data(&outputs[0]);
    harness.pool.return_data_value_vec(outputs);

    let max_in = 0.1;
    let max_out = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max_out > max_in * 2.0,
        "Distortion should boost signal (got {max_out} vs {max_in})"
    );
}

/// Absolute bypass: with distortion=0 and no effects, output should be passthrough.
#[test]
fn test_effects_bypass_passthrough() {
    let mut harness = TestHarness::new();
    let mut effects = EffectsNode {
        drive: 0.0,
        ..EffectsNode::default()
    };

    let frames = 100;
    let mut input_data = vec![0.0; frames];
    for (i, val) in input_data.iter_mut().enumerate() {
        *val = (i as f32 * 0.05).sin() * 0.5;
    }
    let mut input_data_stereo = Vec::new();
    for &val in &input_data {
        input_data_stereo.push(val);
        input_data_stereo.push(val);
    }

    let input_buf = harness.create_audio(&input_data_stereo, 2);
    let outputs = harness.process(&mut effects, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);
    harness.pool.return_data_value_vec(outputs);

    let channels = 2;
    let mut max_diff = 0.0f32;
    for (i, &input_val) in input_data.iter().enumerate() {
        if i * channels < data.len() {
            let output_val = data[i * channels];
            let diff = (output_val - input_val).abs();
            max_diff = max_diff.max(diff);
        }
    }

    assert!(
        max_diff < 0.15,
        "With distortion=0, output should be close to passthrough, max diff={max_diff}"
    );
}

/// Verify that higher distortion produces more saturation.
#[test]
fn test_effects_drive_increases_saturation() {
    let mut harness = TestHarness::new();

    let mut measure_harmonic_content = |distortion: f32| -> f32 {
        let mut effects = EffectsNode {
            drive: distortion,
            ..EffectsNode::default()
        };

        let frames = 4410; // 100ms
        let mut input_data = vec![0.0; frames];
        for (i, val) in input_data.iter_mut().enumerate() {
            *val = (i as f32 * 0.1).sin() * 0.3;
        }

        let input_buf = harness.create_audio(&input_data, 1);
        let outputs = harness.process(&mut effects, vec![input_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);
        harness.pool.return_data_value_vec(outputs);

        // Measure total energy (RMS) - more distortion = more energy from harmonics
        let channels = 2;
        let rms: f32 = data.iter().step_by(channels).map(|x| x * x).sum::<f32>()
            / (data.len() / channels) as f32;
        rms.sqrt()
    };

    let rms_low = measure_harmonic_content(0.1);
    let rms_high = measure_harmonic_content(0.9);

    assert!(
        rms_high > rms_low,
        "Higher distortion should produce more energy: low={rms_low}, high={rms_high}"
    );
}
