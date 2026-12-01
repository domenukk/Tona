use audio_engine::modules::dj_eq::DjEqNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_dj_eq_parameters() {
    let mut node = DjEqNode::default();

    node.set_parameter("low", DataValue::Control(0.8));
    node.set_parameter("mid", DataValue::Control(0.3));
    node.set_parameter("high", DataValue::Control(0.6));

    if let Some(DataValue::Control(v)) = node.get_parameter("low") {
        assert_eq!(v, 0.8);
    } else {
        panic!("low parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mid") {
        assert_eq!(v, 0.3);
    } else {
        panic!("mid parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("high") {
        assert_eq!(v, 0.6);
    } else {
        panic!("high parameter not found");
    }
}

#[test]
fn test_dj_eq_process_produces_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjEqNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.5),    // low
        create_control_input(0.5),    // mid
        create_control_input(0.5),    // high
        create_control_input(250.0),  // low_mid_freq
        create_control_input(2500.0), // mid_high_freq
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);
    assert_eq!(out_buf.len(), frames * channels);

    // At unity gains (0.5), output should be non-silent for non-silent input
    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "DJ EQ should produce non-silent output at unity"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_eq_kill_all_bands() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjEqNode::default();

    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    // Run several iterations to let the filter settle
    for _ in 0..20 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(0.0), // low = kill
            create_control_input(0.0), // mid = kill
            create_control_input(0.0), // high = kill
            create_control_input(250.0),
            create_control_input(2500.0),
        ];
        let batch = DataBatch::new(inputs);
        let _outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
    }

    // After settling with all bands killed, output should be near zero
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.0),
        create_control_input(0.0),
        create_control_input(0.0),
        create_control_input(250.0),
        create_control_input(2500.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    let max_sample = out_buf.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(
        max_sample < 0.05,
        "All bands killed should produce near-silent output, got max {max_sample}"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_eq_mock_methods() {
    let mut node = DjEqNode::default();

    node.activate(44100.0, 64);

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());

    node.reset();
    node.deactivate();
}
