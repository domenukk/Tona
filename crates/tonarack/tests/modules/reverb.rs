use tonarack::{audio::graph::GraphNode, modules::reverb::ReverbNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_reverb_processing_modes() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ReverbNode::default();
    let frames = 64;

    // Test FDN Mode (Mode 0.0)
    {
        let inputs = vec![
            create_audio_input(frames, 2, 1.0), // in
            create_control_input(0.5),          // mix
            create_control_input(0.5),          // decay
            create_control_input(0.5),          // damping
            create_control_input(20.0),         // pre_delay
            create_control_input(1.0),          // width
            create_control_input(0.0),          // mode: FDN
        ];
        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        let outputs = node
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, 2);
        let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(max > 0.01, "FDN reverb output too low");
    }

    // Test Spring Mode (Mode 1.0)
    {
        let inputs = vec![
            create_audio_input(frames, 2, 1.0), // in
            create_control_input(0.5),          // mix
            create_control_input(0.5),          // decay
            create_control_input(0.5),          // damping
            create_control_input(20.0),         // pre_delay
            create_control_input(1.0),          // width
            create_control_input(1.0),          // mode: Spring
            create_control_input(0.5),          // tension
        ];
        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        let outputs = node
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, 2);
        let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(max > 0.01, "Spring reverb output too low");
    }

    // Test Shimmer Mode (Mode 2.0)
    {
        let inputs = vec![
            create_audio_input(frames, 2, 1.0), // in
            create_control_input(0.5),          // mix
            create_control_input(0.5),          // decay (mapped to size)
            create_control_input(0.5),          // damping
            create_control_input(20.0),         // pre_delay
            create_control_input(1.0),          // width
            create_control_input(2.0),          // mode: Shimmer
            create_control_input(0.5),          // tension
            create_control_input(0.5),          // shimmer
        ];
        let inputs = tonarack::audio::graph::DataBatch::new(inputs);
        let outputs = node
            .process_buffer(inputs, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, 2);
        let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(max > 0.01, "Shimmer reverb output too low");
    }
}
