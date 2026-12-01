use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::limiter::LimiterNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_limiter_limiting() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LimiterNode::default();
    let frames = 64;
    // High input (2.0)
    let inputs = vec![create_audio_input(frames, 2, 2.0)];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let buf = expect_audio_output(&outputs, 0, frames, 2);

    for s in buf {
        assert!(
            s.abs() < 1.1,
            "Expected limiting to <= 1.0 (allow small overshoot)"
        );
    }
}
