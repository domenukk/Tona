use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::multitap_delay::MultiTapDelayNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_multitap_delay_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MultiTapDelayNode::default();

    node.set_parameter("time", tonarack::audio::graph::DataValue::Control(350.0));
    node.set_parameter("feedback", tonarack::audio::graph::DataValue::Control(0.4));
    node.set_parameter("mix", tonarack::audio::graph::DataValue::Control(0.5));
    node.set_parameter("damping", tonarack::audio::graph::DataValue::Control(0.25));
    node.set_parameter("spread", tonarack::audio::graph::DataValue::Control(0.8));
    node.set_parameter("pattern", tonarack::audio::graph::DataValue::Control(2.0)); // Triplet

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        in_buf.as_raw_mut()[i] = 0.5;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(in_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "MultiTapDelay sample {i} must be finite");
        assert!(
            s.abs() <= 2.0,
            "MultiTapDelay sample {i} must be bounded, got {s}"
        );
    }
}
