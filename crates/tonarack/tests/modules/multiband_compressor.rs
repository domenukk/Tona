use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::multiband_compressor::MultibandCompressorNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_multiband_compressor_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MultibandCompressorNode::default();
    let frames = 64;
    node.activate(context.sample_rate, frames);

    node.set_parameter("low_thresh", DataValue::Control(-60.0));
    node.set_parameter("low_ratio", DataValue::Control(20.0));
    node.set_parameter("low_attack", DataValue::Control(0.5));
    node.set_parameter("mix", DataValue::Control(1.0));

    let input_lin = 0.5;
    let warmup_blocks = (node.latency_samples() as usize).div_ceil(frames) + 8;
    let mut last_out = Vec::new();
    for _ in 0..warmup_blocks {
        let inputs = vec![create_audio_input(frames, 2, input_lin)];
        let outputs = node
            .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
            .into_inner();
        last_out = expect_audio_output(&outputs, 0, frames, 2);
    }

    let max_val = last_out.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(max_val > 0.0, "Multiband compressor should produce audio");
    assert!(
        max_val < input_lin,
        "Multiband compressor should reduce gain with low threshold, got {max_val}"
    );
}
