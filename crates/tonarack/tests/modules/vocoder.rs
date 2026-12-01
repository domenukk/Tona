use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::vocoder::VocoderNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_vocoder_parameters() {
    let mut node = VocoderNode::default();

    let params = [("bands", 16.0), ("mix", 0.5)];

    for (name, val) in params {
        node.set_parameter(name, DataValue::Control(val));
        if let Some(DataValue::Control(v)) = node.get_parameter(name) {
            assert_eq!(v, val, "Parameter {name} mismatch");
        } else {
            panic!("Failed to get parameter {name}");
        }
    }
}

#[test]
fn test_vocoder_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = VocoderNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // input (modulator)
            create_audio_input(frames, channels, 0.5), // carrier
            create_control_input(16.0),                // bands
            create_control_input(0.5),                 // mix
        ];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);
        assert_eq!(out_buf.len(), frames * channels);
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_vocoder_mock_methods() {
    let mut node = VocoderNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
