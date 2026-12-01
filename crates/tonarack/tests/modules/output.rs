use tonarack::{audio::graph::GraphNode, modules::output::OutputNode};

use crate::common::{TestContextBuilder, create_audio_input};

#[test]
fn test_output_node_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = OutputNode::default();
    let frames = 64;

    let inputs = vec![create_audio_input(frames, 2, 0.5)];
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // OutputNode should produce output without panicking
    assert!(
        !outputs.is_empty(),
        "OutputNode should produce at least one output"
    );
}
