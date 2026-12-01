use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::noise_gate::NoiseGateNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_noise_gate_gating() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = NoiseGateNode::default();
    let frames = 64;

    // Threshold usually around -40dB or -60dB.
    // Input very quiet (noise floor)
    let inputs = vec![
        create_audio_input(frames, 2, 0.0001),
        create_control_input(-20.0), // Threshold (dB)
    ];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let buf = expect_audio_output(&outputs, 0, frames, 2);

    // Should be silenced (0.0) or ramping down
    if let Some(last) = buf.last() {
        assert!(last.abs() < 0.0001, "Expected gating active");
    }
}
