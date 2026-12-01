use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::resonator::ResonatorNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_resonator_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ResonatorNode::default();

    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("damping", DataValue::Control(0.9));

    let frames = 256;
    let mut imp = vec![0.0; frames * 2];
    imp[0] = 1.0;
    imp[1] = 1.0;

    let audio = audio_engine::graph::AudioBufferPool::audio_from(imp, 2);
    let inputs: Vec<DataValue> = vec![DataValue::Audio(audio)];
    let batch = DataBatch::new(inputs);
    let outputs = node.process_buffer(batch, frames, &mut pool, &context);
    let out_data = outputs.into_inner();
    let out_buf = expect_audio_output(&out_data, 0, frames, 2);

    let max_val = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val > 0.01,
        "Resonator should produce audio from impulse"
    );
}
