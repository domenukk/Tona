use audio_engine::modules::frequency_shifter::FrequencyShifterNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

#[test]
fn test_frequency_shifter_parameters() {
    let mut node = FrequencyShifterNode::default();

    node.set_parameter("shift", DataValue::Control(100.0));
    node.set_parameter("mix", DataValue::Control(0.8));

    if let Some(DataValue::Control(v)) = node.get_parameter("shift") {
        assert_eq!(v, 100.0);
    } else {
        panic!("shift parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, 0.8);
    } else {
        panic!("mix parameter not found");
    }
}

#[test]
fn test_frequency_shifter_process_produces_output() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FrequencyShifterNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(100.0), // shift Hz
        create_control_input(0.5),   // mix
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);
    assert_eq!(out_buf.len(), frames * channels);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Frequency shifter should produce non-silent output"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_frequency_shifter_zero_shift() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FrequencyShifterNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    // The Hilbert FIR filter has a 95-sample group delay (191-tap filter).
    // We must process enough settling buffers to fill the delay line before
    // the in-phase path produces output.
    let settling_buffers = 3; // 3 * 64 = 192 frames > 191-tap filter length
    for _ in 0..settling_buffers {
        let inputs = vec![
            create_audio_input(frames, channels, 0.5),
            create_control_input(0.0), // no shift
            create_control_input(1.0), // full wet
        ];
        let batch = DataBatch::new(inputs);
        let out = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        assert_eq!(out.len(), 1);
    }

    // Now the filter is settled — process one more buffer and check output.
    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(0.0), // no shift
        create_control_input(1.0), // full wet
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    // With zero shift and full wet, output should still be non-zero
    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Zero-shift frequency shifter should still produce output"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_frequency_shifter_negative_shift() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = FrequencyShifterNode::default();

    node.activate(44100.0, 64);

    let frames = 64;
    let channels = 2;

    let inputs = vec![
        create_audio_input(frames, channels, 0.5),
        create_control_input(-200.0), // negative shift
        create_control_input(0.5),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, channels);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Negative frequency shift should produce output"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_frequency_shifter_mock_methods() {
    let mut node = FrequencyShifterNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 95);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
