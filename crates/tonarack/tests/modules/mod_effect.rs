use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode},
    modules::mod_effect::ModEffectNode,
};

use crate::common::{TestContextBuilder, create_audio_input, expect_audio_output};

#[test]
fn test_mod_effect_instantiation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ModEffectNode::default();
    node.set_parameter("mix", DataValue::Control(0.0));
    let frames = 64;

    let inputs = vec![create_audio_input(frames, 2, 0.5)];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), frames, &mut pool, &context)
        .into_inner();
    let buf = expect_audio_output(&outputs, 0, frames, 2);

    // Expect mostly dry signal
    for s in buf {
        assert!((s - 0.5).abs() < 0.05);
    }
}
