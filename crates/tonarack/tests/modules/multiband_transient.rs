use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::multiband_transient::MultibandTransientNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_multiband_transient_module_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MultibandTransientNode::default();

    node.set_parameter(
        "low_attack",
        tonarack::audio::graph::DataValue::Control(3.0),
    );
    node.set_parameter(
        "low_sustain",
        tonarack::audio::graph::DataValue::Control(-1.0),
    );
    node.set_parameter(
        "mid_attack",
        tonarack::audio::graph::DataValue::Control(0.0),
    );
    node.set_parameter(
        "mid_sustain",
        tonarack::audio::graph::DataValue::Control(0.0),
    );
    node.set_parameter(
        "high_attack",
        tonarack::audio::graph::DataValue::Control(2.0),
    );
    node.set_parameter(
        "high_sustain",
        tonarack::audio::graph::DataValue::Control(0.0),
    );
    node.set_parameter(
        "crossover_low",
        tonarack::audio::graph::DataValue::Control(220.0),
    );
    node.set_parameter(
        "crossover_high",
        tonarack::audio::graph::DataValue::Control(3500.0),
    );
    node.set_parameter("mix", tonarack::audio::graph::DataValue::Control(1.0));
    node.set_parameter("gain", tonarack::audio::graph::DataValue::Control(1.0));

    let frames = 512;
    let mut in_buf = pool.get_audio_buffer(frames, 2);
    for i in 0..(frames * 2) {
        let t = i as f32 / 48000.0;
        in_buf.as_raw_mut()[i] = (2.0 * core::f32::consts::PI * 100.0 * t).sin() * 0.5;
    }

    let batch = DataBatch::new(vec![tonarack::audio::graph::DataValue::Audio(in_buf)]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(
            s.is_finite(),
            "MultibandTransient sample {i} must be finite"
        );
    }
}
