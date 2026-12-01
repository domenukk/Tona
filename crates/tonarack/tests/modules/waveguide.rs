use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::waveguide::WaveguideNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_waveguide_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = WaveguideNode::default();

    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("feedback", DataValue::Control(0.99));
    node.set_parameter("mix", DataValue::Control(1.0));

    let frames = 512;
    let inputs: Vec<DataValue> = vec![create_audio_input(frames, 2, 0.1)];
    let batch = DataBatch::new(inputs);
    let outputs = node.process_buffer(batch, frames, &mut pool, &context);
    let out_data = outputs.into_inner();
    let out_buf = expect_audio_output(&out_data, 0, frames, 2);

    let max_val = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_val > 0.01, "Waveguide should produce audio from noise");
}
