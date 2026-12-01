use tonarack::{audio::graph::GraphNode, modules::spring_reverb::SpringReverbNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_spring_reverb_processing_and_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SpringReverbNode::default();
    let frames = 64;

    let inputs = vec![
        create_audio_input(frames, 2, 1.0), // in
        create_control_input(0.5),          // tension
        create_control_input(0.4),          // damping
        create_control_input(0.5),          // feedback
        create_control_input(0.2),          // drive
        create_control_input(3.0),          // spring_count
        create_control_input(0.5),          // mix
    ];
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.01, "Spring reverb output too low: {max}");
}

#[test]
fn test_spring_reverb_decay_and_spring_counts() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let frames = 64;

    for &spring_count in &[1.0, 3.0, 6.0] {
        let mut node = SpringReverbNode::default();
        let mut max_seen = 0.0f32;

        // Feed multiple blocks (at least 25 blocks = 1600 samples > 15-45ms spring delay)
        for _ in 0..25 {
            let inputs = vec![
                create_audio_input(frames, 2, 0.8),
                create_control_input(0.7),
                create_control_input(0.3),
                create_control_input(0.6),
                create_control_input(0.1),
                create_control_input(spring_count),
                create_control_input(1.0), // 100% wet
            ];
            let inputs = tonarack::audio::graph::DataBatch::new(inputs);
            let outputs = node
                .process_buffer(inputs, frames, &mut pool, &context)
                .into_inner();
            let out_buf = expect_audio_output(&outputs, 0, frames, 2);
            let block_max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            max_seen = max_seen.max(block_max);
        }

        assert!(
            max_seen > 0.001,
            "Expected wet reflection output for spring_count {spring_count}, got max {max_seen}"
        );
    }
}
