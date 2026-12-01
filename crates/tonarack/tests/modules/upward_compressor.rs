use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::upward_compressor::UpwardCompressorNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_upward_compressor_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = UpwardCompressorNode::default();

    node.set_parameter(
        "threshold",
        tonarack::audio::graph::DataValue::Control(-20.0),
    );
    node.set_parameter("ratio", tonarack::audio::graph::DataValue::Control(2.5));
    node.set_parameter("attack", tonarack::audio::graph::DataValue::Control(0.010));
    node.set_parameter("release", tonarack::audio::graph::DataValue::Control(0.050));
    node.set_parameter(
        "max_boost_db",
        tonarack::audio::graph::DataValue::Control(18.0),
    );
    node.set_parameter("knee", tonarack::audio::graph::DataValue::Control(3.0));
    node.set_parameter("mix", tonarack::audio::graph::DataValue::Control(1.0));
    node.set_parameter("gain", tonarack::audio::graph::DataValue::Control(1.0));

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        let t = i as f32 / 48000.0;
        in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.05;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(in_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "UpwardCompressor sample {i} must be finite");
    }
}
