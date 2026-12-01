use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::transient_shaper::TransientShaperNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_transient_shaper_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = TransientShaperNode::default();
    let frames = 64;

    // Default attack and sustain are 0.0 dB, so it should be passthrough.
    node.attack = 0.0;
    node.sustain = 0.0;

    let inputs = vec![
        create_audio_input(frames, 2, 0.5), // Audio input
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Expect input to match output
    assert!(
        (out_buf[0] - 0.5).abs() < 1e-4,
        "Expected 0.5 but got {}",
        out_buf[0]
    );
}
