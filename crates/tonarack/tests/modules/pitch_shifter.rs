use audio_engine::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::pitch_shifter::PitchShifterNode,
};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_pitch_shifter_parameters() {
    let mut node = PitchShifterNode::default();

    // Set parameter
    node.set_parameter("pitch", DataValue::Control(12.0));
    node.set_parameter("window_size", DataValue::Control(40.0));
    node.set_parameter("mix", DataValue::Control(0.5));
    node.set_parameter("formant_preserve", DataValue::Control(1.0));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("pitch") {
        assert_eq!(v, 12.0);
    } else {
        panic!("pitch parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("window_size") {
        assert_eq!(v, 40.0);
    } else {
        panic!("window_size parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.5);
    } else {
        panic!("mix parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("formant_preserve") {
        assert_eq!(v, 1.0);
    } else {
        panic!("formant_preserve parameter not found");
    }
}

#[test]
fn test_pitch_shifter_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = PitchShifterNode::default();

    node.set_parameter("pitch", DataValue::Control(5.0));
    node.set_parameter("window_size", DataValue::Control(50.0));
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("formant_preserve", DataValue::Control(0.0));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..5 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5), // in
            create_control_input(5.0),                 // pitch
            create_control_input(50.0),                // window_size
            create_control_input(1.0),                 // mix
            create_control_input(0.0),                 // formant_preserve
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
fn test_pitch_shifter_mock_methods() {
    let mut node = PitchShifterNode::default();

    node.activate(44100.0, 64);

    let expected_latency = (node.window_size.clamp(5.0, 100.0) * 0.001 * 44100.0 * 0.5) as u32;
    let latency = node.latency_samples();
    assert_eq!(latency, expected_latency);
    assert!(latency > 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());

    node.reset();
    node.deactivate();
}
