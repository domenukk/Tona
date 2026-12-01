use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::chord_resonator::ChordResonatorNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_chord_resonator_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ChordResonatorNode::default();

    node.set_parameter("root", tonarack::audio::graph::DataValue::Control(50.0)); // D3
    node.set_parameter("chord", tonarack::audio::graph::DataValue::Control(1.0)); // Maj7
    node.set_parameter("decay", tonarack::audio::graph::DataValue::Control(1.5));
    node.set_parameter("damping", tonarack::audio::graph::DataValue::Control(0.3));
    node.set_parameter("spread", tonarack::audio::graph::DataValue::Control(0.7));
    node.set_parameter("mix", tonarack::audio::graph::DataValue::Control(0.6));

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
        assert!(s.is_finite(), "ChordResonator sample {i} must be finite");
        assert!(
            s.abs() <= 3.0,
            "ChordResonator sample {i} must be bounded, got {s}"
        );
    }
}
