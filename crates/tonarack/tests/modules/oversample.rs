use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::{amplifier::AmplifierNode, oversample::OversampleNode},
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_oversample_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let gain_node = Box::new(AmplifierNode::default());

    let mut node = OversampleNode::new(gain_node);

    let frames = 64;
    let input_lin = 0.5;

    // Process a few blocks to allow filters to stabilize
    let mut outputs = vec![];
    for _ in 0..10 {
        let batch = DataBatch::new(vec![create_audio_input(frames, 2, input_lin)]);
        outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
    }

    // Should pass through (Oversample -> Gain 1.0 -> Downsample ~= Input)
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    // AmplifierNode applies unity stereo balance (1.0 gain at pan=0.0) for already-stereo 2-channel inputs.
    let expected = input_lin;
    assert!(
        (out_buf[frames].abs() - expected).abs() < 0.05,
        "Oversampling transparency failed: got {}",
        out_buf[frames]
    );
}
