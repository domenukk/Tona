use audio_engine::modules::dj_filter::DjFilterNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_dj_filter_parameters() {
    let mut node = DjFilterNode::default();

    node.set_parameter("filter_color", DataValue::Control(0.8));

    if let Some(DataValue::Control(v)) = node.get_parameter("filter_color") {
        assert_eq!(v, 0.8);
    } else {
        panic!("filter_color parameter not found");
    }
}

#[test]
fn test_dj_filter_bypass_at_center() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjFilterNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    // At center (0.5), DJ filter should be bypass (passthrough)
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.5), // center = bypass
        create_control_input(0.0), // tilt x
        create_control_input(0.0), // tilt y
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // At bypass, output should match input closely
    for &sample in &out_buf {
        assert!(
            (sample - 0.5).abs() < 0.01,
            "DJ filter at center should pass through, got {sample}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_filter_lp_mode() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DjFilterNode::default();

    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    // Run many iterations to let the filter settle with DC input and LP mode
    for _ in 0..20 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(0.0), // full LP
            create_control_input(0.0),
            create_control_input(0.0),
        ];
        let batch = DataBatch::new(inputs);
        let _outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
    }

    // After settling, LP with DC input should preserve signal
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.0),
        create_control_input(0.0),
        create_control_input(0.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // DC signal should pass through LP filter (LP passes low frequencies / DC)
    let has_nonzero = out_buf.iter().any(|&s| s.abs() > 0.01);
    assert!(has_nonzero, "LP filter should pass DC signal");

    node.reset();
    node.deactivate();
}

#[test]
fn test_dj_filter_mock_methods() {
    let mut node = DjFilterNode::default();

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
