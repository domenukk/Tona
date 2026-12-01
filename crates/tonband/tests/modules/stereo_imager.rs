use tonband::{graph::GraphNode, modules::stereo_imager::StereoImagerNode};

use crate::harness::TestHarness;

#[test]
fn test_stereo_imager_width_one_identity() {
    let mut harness = TestHarness::new();
    let mut node = StereoImagerNode::default();

    // Width = 1.0 should be identity (no change)
    node.set_parameter("width", harness.create_control(1.0));

    let frames = 100;
    let mut input_data = vec![0.0; frames * 2];
    for i in 0..frames {
        input_data[i * 2] = 1.0; // L
        input_data[i * 2 + 1] = -1.0; // R (out of phase)
    }

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for i in 0..frames * 2 {
        assert!(
            (data[i] - input_data[i]).abs() < 1e-5,
            "Width=1.0 should be identity. Expected {}, got {}",
            input_data[i],
            data[i]
        );
    }
}

#[test]
fn test_stereo_imager_width_zero_mono() {
    let mut harness = TestHarness::new();
    let mut node = StereoImagerNode::default();

    // Width = 0.0 should be mono (L == R)
    node.set_parameter("width", harness.create_control(0.0));

    let frames = 100;
    let mut input_data = vec![0.0; frames * 2];
    for i in 0..frames {
        input_data[i * 2] = 1.0; // L
        input_data[i * 2 + 1] = 0.0; // R
    }

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for i in 0..frames {
        let l = data[i * 2];
        let r = data[i * 2 + 1];
        assert!(
            (l - r).abs() < 1e-5,
            "Width=0.0 should be mono. L={l}, R={r}"
        );
        // Energy check: (1.0 + 0.0)/2 = 0.5
        assert!((l - 0.5).abs() < 1e-5, "Expected 0.5 for mono sum, got {l}");
    }
}

#[test]
fn test_stereo_imager_width_two_extra_wide() {
    let mut harness = TestHarness::new();
    let mut node = StereoImagerNode::default();

    // Width = 2.0 should boost side signal
    node.set_parameter("width", harness.create_control(2.0));

    let frames = 100;
    let mut input_data = vec![0.0; frames * 2];
    for i in 0..frames {
        input_data[i * 2] = 1.0; // L
        input_data[i * 2 + 1] = 0.0; // R
    }

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for i in 0..frames {
        let l = data[i * 2];
        let r = data[i * 2 + 1];
        // L = Mid - (Side * 2.0) = 1.5; R = Mid + (Side * 2.0) = -0.5.
        assert!(
            (l - 1.5).abs() < 1e-5,
            "Expected L=1.5 for Width=2.0, got {l}"
        );
        assert!(
            (r - (-0.5)).abs() < 1e-5,
            "Expected R=-0.5 for Width=2.0, got {r}"
        );
    }
}
