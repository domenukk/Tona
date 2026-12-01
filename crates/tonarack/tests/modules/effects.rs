use tonarack::{audio::graph::GraphNode, modules::effects::EffectsNode};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_distortion_effect() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = EffectsNode {
        drive: 1.0, // Set drive directly as it is a parameter, not a port
        ..Default::default()
    };
    let frames = 64;

    // EffectsNode Inputs: Only Audio input is a port
    let inputs = vec![create_audio_input(frames, 2, 2.0)];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    assert!(out_buf[0].is_finite());
    assert!(out_buf[0].abs() < 1.9, "Distortion did not limit signal");
}
