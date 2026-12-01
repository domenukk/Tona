use tonband::{graph::GraphNode, modules::audio_mod_matrix::AudioModMatrixNode};

use crate::harness::TestHarness;

const FRAMES: usize = 256;

#[test]
fn test_mod_matrix_default_silent() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioModMatrixNode::default();
    assert_ne!(node.definition().name.len(), 0);
    // Default matrix is all zeros, so output should be silent
    let signal: Vec<f32> = vec![0.5; FRAMES * 2];
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(
        TestHarness::is_silent(&outputs[0]),
        "All-zero matrix should produce silent output"
    );
}

#[test]
fn test_mod_matrix_identity_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = AudioModMatrixNode::default();
    // Set diagonal to 1.0 for identity routing
    node.matrix[0][0] = 1.0;
    node.matrix[1][1] = 1.0;

    let signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / 44_100.0).sin())
        .collect();
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(
        !TestHarness::is_silent(&outputs[0]),
        "Identity matrix should pass through audio"
    );
}
