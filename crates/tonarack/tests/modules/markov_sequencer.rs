use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::markov_sequencer::MarkovSequencerNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_markov_sequencer_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MarkovSequencerNode::default();

    node.set_parameter("matrix", tonarack::audio::graph::DataValue::Control(0.0)); // PopLead
    node.set_parameter("scale", tonarack::audio::graph::DataValue::Control(4.0)); // Dorian
    node.set_parameter("root", tonarack::audio::graph::DataValue::Control(2.0)); // D
    node.set_parameter("octaves", tonarack::audio::graph::DataValue::Control(2.0));
    node.set_parameter(
        "randomness",
        tonarack::audio::graph::DataValue::Control(1.0),
    );

    let frames = 512;
    let mut clk_buf = pool.get_audio_buffer(frames, 1);
    // Generate clock pulses every 64 samples
    for i in 0..frames {
        clk_buf.as_raw_mut()[i] = if (i % 64) < 8 { 1.0 } else { 0.0 };
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(clk_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let cv_buf = expect_audio_output(&outputs, 0, frames, 1);

    for (i, &s) in cv_buf.iter().enumerate() {
        assert!(
            s.is_finite(),
            "MarkovSequencer CV sample {i} must be finite"
        );
    }
}
