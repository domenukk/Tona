use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::lofi_deck::LoFiDeckNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_lofi_deck_module_head_bump_and_wear() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LoFiDeckNode::default();

    node.set_parameter("head_bump", tonarack::audio::graph::DataValue::Control(0.8));
    node.set_parameter("wear", tonarack::audio::graph::DataValue::Control(0.4));
    node.set_parameter("azimuth", tonarack::audio::graph::DataValue::Control(0.5));
    node.set_parameter("crackle", tonarack::audio::graph::DataValue::Control(0.1));
    node.set_parameter("pops", tonarack::audio::graph::DataValue::Control(0.05));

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
        assert!(s.is_finite(), "LoFi sample {i} must be finite");
        assert!(s.abs() <= 2.0, "LoFi sample {i} must be bounded, got {s}");
    }
}
