use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::live_looper::LiveLooperNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_live_looper_record_play() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LiveLooperNode::default();
    let frames = 64;

    // Set mix to 1.0 (Wet only) to hear only the loop
    node.mix = 1.0;
    node.quantize = 0.0; // Free mode

    // Block 1: Record
    let inputs = vec![
        create_audio_input(frames, 2, 0.5),
        create_control_input(1.0), // Record
        create_control_input(0.0), // Play
    ];
    node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &context);

    // Block 2: Stop Record
    let inputs = vec![
        create_audio_input(frames, 2, 0.5),
        create_control_input(0.0), // Stop Record
        create_control_input(0.0),
    ];
    node.process_buffer(DataBatch::new(inputs), frames, &mut pool, &context);

    // Block 3: Play
    let inputs = vec![
        create_audio_input(frames, 2, 0.0), // Silence
        create_control_input(0.0),
        create_control_input(1.0), // Play
    ];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Expect recorded audio (~0.5)
    assert!(out_buf[0] > 0.4, "Expected ~0.5 but got {}", out_buf[0]);
}
