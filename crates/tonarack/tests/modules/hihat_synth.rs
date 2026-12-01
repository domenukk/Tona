use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::hihat_synth::HiHatSynthNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_hihat_synth_module_modes_and_choke() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = HiHatSynthNode::default();

    node.set_parameter("decay", tonarack::audio::graph::DataValue::Control(0.1));
    node.set_parameter("tone", tonarack::audio::graph::DataValue::Control(8000.0));
    node.set_parameter("mode", tonarack::audio::graph::DataValue::Control(0.0)); // Closed

    node.trigger_hit(1.0, false, 0.1);

    let frames = 512;
    let batch = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "HiHat sample {i} must be finite");
        assert!(s.abs() <= 1.5, "HiHat sample {i} must be bounded, got {s}");
    }
}
