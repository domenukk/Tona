use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::clap_synth::ClapSynthNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_clap_synth_module_flam_and_decay() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ClapSynthNode::default();

    node.set_parameter("decay", tonarack::audio::graph::DataValue::Control(0.25));
    node.set_parameter("spread", tonarack::audio::graph::DataValue::Control(0.012));
    node.set_parameter("tone", tonarack::audio::graph::DataValue::Control(1200.0));

    node.trigger_hit(1.0);

    let frames = 1024;
    let batch = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Clap sample {i} must be finite");
        assert!(s.abs() <= 1.5, "Clap sample {i} must be bounded, got {s}");
    }
}
