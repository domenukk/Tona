use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::logic_gate::LogicGateNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_logic_gate_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = LogicGateNode::default();

    node.set_parameter("mode", tonarack::audio::graph::DataValue::Control(2.0)); // XOR
    node.set_parameter(
        "ratchet_count",
        tonarack::audio::graph::DataValue::Control(1.0),
    );

    let frames = 512;
    let mut a_buf = pool.get_audio_buffer(frames, 1);
    let mut b_buf = pool.get_audio_buffer(frames, 1);

    for i in 0..frames {
        a_buf.as_raw_mut()[i] = if (i % 64) < 16 { 1.0 } else { 0.0 };
        b_buf.as_raw_mut()[i] = if (i % 32) < 16 { 1.0 } else { 0.0 };
    }

    let batch = DataBatch::new(vec![
        tonarack::audio::graph::DataValue::Audio(a_buf),
        tonarack::audio::graph::DataValue::Audio(b_buf),
    ]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 1);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "LogicGate out sample {i} must be finite");
    }
}
