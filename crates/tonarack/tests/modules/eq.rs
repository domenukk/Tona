use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::eq::EqNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_eq_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = EqNode::default();
    let frames = 64;
    // Flat EQ should pass signal relatively unchanged (maybe phase shift, but gain ~1)
    let inputs = vec![create_audio_input(frames, 2, 0.5)];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let buf = expect_audio_output(&outputs, 0, frames, 2);

    for s in buf {
        assert!((s - 0.5).abs() < 0.1, "Expected ~flat response");
    }
}
