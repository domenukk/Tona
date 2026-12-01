use audio_engine::graph::GraphNode;
use tonarack::{audio::graph::DataBatch, modules::phaser::PhaserNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_phaser_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PhaserNode::default();
    let frames = 64;

    // Inputs: Audio, Rate, Depth, Feedback, Mix, Freq
    let inputs = vec![
        create_audio_input(frames, 2, 0.5), // Audio (0.5 DC)
        create_control_input(1.0),          // Rate
        create_control_input(0.5),          // Depth
        create_control_input(0.5),          // Feedback
        create_control_input(0.5),          // Mix
        create_control_input(0.5),          // Freq
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for &sample in &out_buf {
        assert!(sample.is_finite(), "Phaser output produced NaN or Inf");
    }
}
