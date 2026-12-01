use audio_engine::modules::grain_delay::GrainDelayNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_grain_delay_parameters() {
    let mut node = GrainDelayNode::default();

    node.set_parameter("time", DataValue::Control(0.5));
    node.set_parameter("pitch", DataValue::Control(-3.0));
    node.set_parameter("size", DataValue::Control(0.05));
    node.set_parameter("mix", DataValue::Control(0.7));

    if let Some(DataValue::Control(v)) = node.get_parameter("time") {
        assert_eq!(v, 0.5);
    } else {
        panic!("time parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("pitch") {
        assert_eq!(v, -3.0);
    } else {
        panic!("pitch parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("size") {
        assert_eq!(v, 0.05);
    } else {
        panic!("size parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.7);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_grain_delay_process() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();

    node.set_parameter("time", DataValue::Control(0.1));
    node.set_parameter("pitch", DataValue::Control(0.0));
    node.set_parameter("size", DataValue::Control(0.05));
    node.set_parameter("mix", DataValue::Control(0.5));

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..10 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(0.1),  // time
            create_control_input(0.0),  // pitch
            create_control_input(0.05), // size
            create_control_input(0.5),  // mix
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
fn test_grain_delay_output_bounded() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();

    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("pitch", DataValue::Control(12.0));
    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    for _ in 0..20 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.8),
            create_control_input(0.2),
            create_control_input(12.0),
            create_control_input(0.1),
            create_control_input(1.0),
        ];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);

        for &s in &out_buf {
            assert!(s.is_finite(), "Output must be finite, got {s}");
        }
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_grain_delay_silence_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();
    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let inputs = vec![
        create_audio_input(frames, channels, 0.0),
        create_control_input(0.1),
        create_control_input(0.0),
        create_control_input(0.05),
        create_control_input(1.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    let max_abs = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silent output, got max={max_abs}"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_grain_delay_mock_methods() {
    let mut node = GrainDelayNode::default();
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

#[test]
fn test_grain_delay_mix_zero_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();
    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;
    let input_value = 0.5;

    let inputs = vec![
        create_audio_input(frames, channels, input_value),
        create_control_input(0.1),
        create_control_input(0.0),
        create_control_input(0.05),
        create_control_input(0.0), // mix = 0 (dry)
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // Mix=0 should pass dry signal through
    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Mix=0 should produce non-silent output from non-silent input"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_grain_delay_processing_produces_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();
    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    // Feed signal to build up delay buffer
    for _ in 0..20 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.7),
            create_control_input(0.05),
            create_control_input(0.0),
            create_control_input(0.05),
            create_control_input(1.0),
        ];
        let batch = DataBatch::new(inputs);
        node.process_buffer(batch, frames, &mut pool, &context);
    }

    // Now process and check output
    let inputs = vec![
        create_audio_input(frames, channels, 0.7),
        create_control_input(0.05),
        create_control_input(0.0),
        create_control_input(0.05),
        create_control_input(1.0),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Grain delay should produce non-silent output after warmup"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_grain_delay_multi_block_stability() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = GrainDelayNode::default();
    node.activate(44100.0, 256);

    let frames = 256;
    let channels = 2;

    for block in 0..50 {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(0.2),
            create_control_input(5.0),
            create_control_input(0.08),
            create_control_input(0.8),
        ];
        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        let out_buf = expect_audio_output(&outputs, 0, frames, channels);

        for &s in &out_buf {
            assert!(
                s.is_finite(),
                "Block {block}: output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: output should be bounded, got {s}"
            );
        }
    }

    node.reset();
    node.deactivate();
}
