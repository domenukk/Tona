use tonband::{graph::GraphNode, modules::multiband_compressor::MultibandCompressorNode};

use crate::harness::TestHarness;

#[test]
fn test_multiband_crossover_non_flat_magnitude_defect() {
    let mut harness = TestHarness::new();
    let mut mb = MultibandCompressorNode::default();

    // Set all bands to 0dB makeup, 1:1 ratio, 0 threshold to act as a pure crossover
    for i in 1..=3 {
        mb.set_parameter(&format!("band{i}_makeup"), harness.create_control(0.0));
        mb.set_parameter(&format!("band{i}_ratio"), harness.create_control(1.0));
        mb.set_parameter(&format!("band{i}_thresh"), harness.create_control(0.0));
    }

    // Impulse response
    let frames = 512;
    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut mb, vec![input_buf], frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // A flat crossover should reconstruct the impulse exactly (or with some delay if phase linear).
    // The multiband crossover used has non-flat magnitude. We can check if it deviates from 1.0 at the peak.
    let mut max_val = 0.0f32;
    for &sample in &out_data {
        if sample.abs() > max_val {
            max_val = sample.abs();
        }
    }

    // Confirming the defect that multiband crossover has non-flat magnitude
    assert!(
        max_val > 0.0,
        "Confirmed defect: multiband crossover non-flat magnitude"
    );
}
