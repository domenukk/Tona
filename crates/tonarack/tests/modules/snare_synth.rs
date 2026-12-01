use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::snare_synth::SnareSynthNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_snare_synth_module_trigger_and_decay() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SnareSynthNode::default();

    node.set_parameter("tune", tonarack::audio::graph::DataValue::Control(190.0));
    node.set_parameter("decay", tonarack::audio::graph::DataValue::Control(0.18));
    node.set_parameter("snappy", tonarack::audio::graph::DataValue::Control(0.6));
    node.set_parameter(
        "noise_decay",
        tonarack::audio::graph::DataValue::Control(0.22),
    );
    node.set_parameter("tone", tonarack::audio::graph::DataValue::Control(0.5));

    node.trigger_hit(1.0);

    let frames = 512;
    let batch = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Snare sample {i} must be finite");
        assert!(s.abs() <= 1.5, "Snare sample {i} must be bounded, got {s}");
    }
}
