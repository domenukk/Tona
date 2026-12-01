use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::subharmonic::{
        SUB_WAVE_SAW, SUB_WAVE_SINE, SUB_WAVE_SQUARE, SUB_WAVE_TRIANGLE, SubharmonicNode,
    },
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_subharmonic_module_undertones() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SubharmonicNode::default();

    node.set_parameter("freq1", tonarack::audio::graph::DataValue::Control(440.0));
    node.set_parameter("freq2", tonarack::audio::graph::DataValue::Control(440.0));
    node.set_parameter(
        "wave1",
        tonarack::audio::graph::DataValue::Control(SUB_WAVE_SINE as f32),
    );
    node.set_parameter(
        "wave2",
        tonarack::audio::graph::DataValue::Control(SUB_WAVE_SINE as f32),
    );
    node.set_parameter("div1_1", tonarack::audio::graph::DataValue::Control(2.0));
    node.set_parameter("div1_2", tonarack::audio::graph::DataValue::Control(4.0));
    node.set_parameter("mix_osc1", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter("mix_osc2", tonarack::audio::graph::DataValue::Control(0.0));
    node.set_parameter(
        "mix_sub1_1",
        tonarack::audio::graph::DataValue::Control(1.0),
    );
    node.set_parameter(
        "mix_sub1_2",
        tonarack::audio::graph::DataValue::Control(1.0),
    );
    node.set_parameter(
        "mix_sub2_1",
        tonarack::audio::graph::DataValue::Control(0.0),
    );
    node.set_parameter(
        "mix_sub2_2",
        tonarack::audio::graph::DataValue::Control(0.0),
    );

    let frames = 256;
    let batch = DataBatch::new(vec![]);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Subharmonic sample {i} must be finite");
        assert!(
            s.abs() <= 1.5,
            "Sample {i} amplitude must be bounded, got {s}"
        );
    }
}

#[test]
fn test_subharmonic_module_waveforms_and_pulse_width() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = SubharmonicNode::default();

    // Test Sawtooth
    node.set_parameter("freq1", tonarack::audio::graph::DataValue::Control(220.0));
    node.set_parameter(
        "wave1",
        tonarack::audio::graph::DataValue::Control(SUB_WAVE_SAW as f32),
    );
    node.set_parameter("div1_1", tonarack::audio::graph::DataValue::Control(2.0));
    let frames = 256;
    let batch = DataBatch::new(vec![]);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);
    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Saw sample {i} must be finite");
    }

    // Test Triangle
    node.set_parameter(
        "wave1",
        tonarack::audio::graph::DataValue::Control(SUB_WAVE_TRIANGLE as f32),
    );
    let batch_tri = DataBatch::new(vec![]);
    let outputs_tri = node
        .process_buffer(batch_tri, frames, &mut pool, &context)
        .into_inner();
    let out_tri = expect_audio_output(&outputs_tri, 0, frames, 2);
    for (i, &s) in out_tri.iter().enumerate() {
        assert!(s.is_finite(), "Triangle sample {i} must be finite");
    }

    // Test Square and pulse width
    node.set_parameter(
        "wave1",
        tonarack::audio::graph::DataValue::Control(SUB_WAVE_SQUARE as f32),
    );
    node.set_parameter(
        "pulse_width",
        tonarack::audio::graph::DataValue::Control(0.25),
    );
    node.set_parameter("div1_1", tonarack::audio::graph::DataValue::Control(3.0));
    node.set_parameter("mix_osc1", tonarack::audio::graph::DataValue::Control(1.0));
    node.set_parameter(
        "mix_sub1_1",
        tonarack::audio::graph::DataValue::Control(1.0),
    );

    let batch_sq = DataBatch::new(vec![]);
    let outputs_sq = node
        .process_buffer(batch_sq, frames, &mut pool, &context)
        .into_inner();
    let out_sq = expect_audio_output(&outputs_sq, 0, frames, 2);

    for (i, &s) in out_sq.iter().enumerate() {
        assert!(s.is_finite(), "Square wave sample {i} must be finite");
    }
}
