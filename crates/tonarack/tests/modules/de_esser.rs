use audio_engine::modules::de_esser::DeEsserNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

const TEST_THRESHOLD_DB: f32 = -14.0;
const DEFAULT_THRESHOLD_DB: f32 = -20.0;

#[test]
fn test_de_esser_parameters() {
    let mut node = DeEsserNode::default();

    // Set parameter
    node.set_parameter("threshold", DataValue::Control(TEST_THRESHOLD_DB));
    node.set_parameter("ratio", DataValue::Control(4.0));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("threshold") {
        assert_eq!(v, TEST_THRESHOLD_DB);
    } else {
        panic!("threshold parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("ratio") {
        assert_eq!(v, 4.0);
    } else {
        panic!("ratio parameter not found");
    }
}

#[test]
fn test_de_esser_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DeEsserNode::default();

    node.set_parameter("threshold", DataValue::Control(DEFAULT_THRESHOLD_DB));
    node.set_parameter("ratio", DataValue::Control(5.0));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;
    let input_lin = 0.5;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, input_lin), // input
            create_control_input(DEFAULT_THRESHOLD_DB),      // threshold (dB)
            create_control_input(5.0),                       // ratio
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
fn test_de_esser_mock_methods() {
    let mut node = DeEsserNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
