use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::soft_clipper::SoftClipperNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_soft_clipper_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SoftClipperNode::default();

    node.set_parameter("drive", tonarack::audio::graph::DataValue::Control(2.0));
    node.set_parameter("knee", tonarack::audio::graph::DataValue::Control(0.6));
    node.set_parameter("threshold", tonarack::audio::graph::DataValue::Control(0.9));
    node.set_parameter("mode", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter(
        "oversample",
        tonarack::audio::graph::DataValue::Control(2.0),
    );
    node.set_parameter("post_gain", tonarack::audio::graph::DataValue::Control(1.0));
    node.set_parameter("mix", tonarack::audio::graph::DataValue::Control(1.0));

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        in_buf.as_raw_mut()[i] = 1.2;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(in_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "SoftClipper sample {i} must be finite");
        assert!(
            s.abs() <= 1.05,
            "SoftClipper sample {i} must be bounded by ceiling, got {s}"
        );
    }
}
