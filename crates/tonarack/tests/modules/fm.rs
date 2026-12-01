use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::fm::FmSynthNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_fm_instantiation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FmSynthNode::new(16);
    let frames = 64;

    let inputs = vec![];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();

    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    assert_eq!(out_buf.len(), 128);
}
