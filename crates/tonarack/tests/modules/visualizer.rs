use tonarack::{audio::graph::GraphNode, modules::visualizer::VisualizerNode};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_visualizer_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = VisualizerNode::new(None);
    let frames = 64;

    let inputs = vec![create_audio_input(frames, 2, 0.5)];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // Visualizer should pass through audio
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    assert!(out_buf[0].abs() > 0.4, "Visualizer blocked audio");
}
