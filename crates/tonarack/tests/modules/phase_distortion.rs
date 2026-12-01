use tonarack::{
    audio::graph::{DataBatch, GraphNode},
    modules::phase_distortion::{CZ_WAVE_RESO_SAW, CZ_WAVE_SAW, PhaseDistortionNode},
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_phase_distortion_module_audio_generation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PhaseDistortionNode::default();

    node.set_parameter("freq", tonarack::audio::graph::DataValue::Control(220.0));
    node.set_parameter("dcw", tonarack::audio::graph::DataValue::Control(0.5));
    node.set_parameter(
        "waveform",
        tonarack::audio::graph::DataValue::Control(CZ_WAVE_SAW as f32),
    );

    let frames = 256;
    let batch = DataBatch::default();
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    let rms: f32 = (out_buf.iter().map(|s| s * s).sum::<f32>() / out_buf.len() as f32).sqrt();
    assert!(
        rms > 0.2,
        "PhaseDistortion should generate audible signal, rms = {rms}"
    );
}

#[test]
fn test_phase_distortion_module_resonant_waveform() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PhaseDistortionNode::default();

    node.set_parameter("freq", tonarack::audio::graph::DataValue::Control(110.0));
    node.set_parameter("dcw", tonarack::audio::graph::DataValue::Control(0.7));
    node.set_parameter(
        "resonance",
        tonarack::audio::graph::DataValue::Control(0.85),
    );
    node.set_parameter(
        "waveform",
        tonarack::audio::graph::DataValue::Control(CZ_WAVE_RESO_SAW as f32),
    );

    let frames = 256;
    let batch = DataBatch::default();
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    for (i, &s) in out_buf.iter().enumerate() {
        assert!(s.is_finite(), "Sample {i} must be finite");
        assert!(s.abs() <= 1.5, "Sample {i} must be bounded, got {s}");
    }
}
