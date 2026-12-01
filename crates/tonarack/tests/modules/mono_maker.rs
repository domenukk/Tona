use audio_engine::modules::mono_maker::MonoMakerNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_mono_maker_parameters() {
    let mut node = MonoMakerNode::default();

    node.set_parameter("crossover", DataValue::Control(200.0));

    if let Some(DataValue::Control(v)) = node.get_parameter("crossover") {
        assert_eq!(v, 200.0);
    } else {
        panic!("crossover parameter not found");
    }
}

#[test]
fn test_mono_maker_process_produces_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MonoMakerNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(120.0), // crossover
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);
    assert_eq!(out_buf.len(), frames * channels);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(has_nonzero, "Mono maker should produce non-silent output");

    node.reset();
    node.deactivate();
}

#[test]
fn test_mono_maker_stereo_input() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = MonoMakerNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    // Run several iterations to let filter settle
    for _ in 0..20 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(120.0),
        ];
        let batch = DataBatch::new(inputs);
        let _outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
    }

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(120.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // With identical L/R input, L and R output should be very similar
    for i in 0..frames {
        let l = out_buf[i * 2];
        let r = out_buf[i * 2 + 1];
        assert!(
            (l - r).abs() < 0.01,
            "Mono maker with identical stereo input should produce identical L/R, got L={l} R={r}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_mono_maker_mock_methods() {
    let mut node = MonoMakerNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
