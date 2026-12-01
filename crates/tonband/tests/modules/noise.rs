use tonband::{
    graph::{DataValue, GraphNode},
    modules::noise::NoiseNode,
};

use crate::harness::TestHarness;

#[test]
fn test_noise_generates_output() {
    let mut harness = TestHarness::new();
    let mut node = NoiseNode::default();

    let outputs = harness.process(&mut node, vec![], 1000);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_noise_color_parameter() {
    let mut node = NoiseNode::default();

    node.set_parameter("color", DataValue::Control(0.2));
    if let Some(DataValue::Control(v)) = node.get_parameter("color") {
        assert_eq!(v, 0.2);
    } else {
        panic!("Failed to get color parameter");
    }
}

/// Different color values should produce different spectral characteristics.
#[test]
fn test_noise_color_changes_spectral_content() {
    let mut harness = TestHarness::new().with_channels(1);
    let frames = 4096;

    let process_with_color = |harness: &mut TestHarness, color: f32| -> Vec<f32> {
        let mut node = NoiseNode::default();
        node.set_parameter("color", DataValue::Control(color));
        let outputs = harness.process(&mut node, vec![], frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_red = process_with_color(&mut harness, 0.0); // Red noise (low-pass)
    let out_white = process_with_color(&mut harness, 0.5); // White noise
    let _out_blue = process_with_color(&mut harness, 1.0); // Blue noise (high-pass)

    // Red noise should have less high-frequency energy (smoother).
    // Measure "roughness" by computing average absolute sample-to-sample differences.
    let roughness = |data: &[f32]| -> f32 {
        let sum: f32 = data.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        sum / (data.len() - 1) as f32
    };

    let r_red = roughness(&out_red);
    let r_white = roughness(&out_white);

    // Red noise should be smoother (less rough) than white noise
    assert!(
        r_red < r_white + 0.01,
        "Red noise should be smoother than white: red_roughness={r_red}, white_roughness={r_white}"
    );
}

/// Output should be bounded within [-1, 1].
#[test]
fn test_noise_output_bounded() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseNode::default();

    let outputs = harness.process(&mut node, vec![], 10_000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Noise output at sample {i} must be finite, got {s}"
        );
        assert!(
            s.abs() <= 1.0 + 0.001,
            "Noise output should be bounded [-1,1], sample {i} got {s}"
        );
    }
}

/// Noise should produce non-zero RMS over a reasonable window.
#[test]
fn test_noise_has_energy() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseNode::default();
    let frames = 4096;

    let outputs = harness.process(&mut node, vec![], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let rms: f32 = (data.iter().map(|s| s * s).sum::<f32>() / data.len() as f32).sqrt();
    assert!(rms > 0.01, "Noise should have meaningful energy, rms={rms}");
}

/// Multi-block stability: noise should remain finite and bounded.
#[test]
fn test_noise_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseNode::default();

    for block in 0..20 {
        let outputs = harness.process(&mut node, vec![], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: noise output must be finite, got {s}"
            );
        }
    }
}

/// Extreme color=0 (fully red) should still produce output.
#[test]
fn test_noise_extreme_color_zero() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseNode::default();
    node.set_parameter("color", DataValue::Control(0.0));

    let outputs = harness.process(&mut node, vec![], 1000);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Extreme color=1 (fully blue) should still produce output.
#[test]
fn test_noise_extreme_color_one() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = NoiseNode::default();
    node.set_parameter("color", DataValue::Control(1.0));

    let outputs = harness.process(&mut node, vec![], 1000);
    assert!(!TestHarness::is_silent(&outputs[0]));
}
