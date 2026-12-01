use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::kick_synth::KickSynthNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_kick_synth_module_trigger_and_decay() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = KickSynthNode::default();

    node.set_parameter("tune", tonarack::audio::graph::DataValue::Control(50.0));
    node.set_parameter("decay", tonarack::audio::graph::DataValue::Control(0.3));
    node.set_parameter(
        "pitch_depth",
        tonarack::audio::graph::DataValue::Control(120.0),
    );
    node.set_parameter(
        "pitch_decay",
        tonarack::audio::graph::DataValue::Control(0.04),
    );
    node.set_parameter("click", tonarack::audio::graph::DataValue::Control(0.5));
    node.set_parameter("drive", tonarack::audio::graph::DataValue::Control(0.3));

    node.trigger_hit(1.0);

    let frames = 512;
    let batch = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Kick sample {i} must be finite");
        assert!(s.abs() <= 1.5, "Kick sample {i} must be bounded, got {s}");
    }
}
