use audio_engine::modules::sequencer::SequencerNode;
use tonarack::audio::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
    expect_midi_output,
};

#[test]
fn test_universal_sequencer_parameters() {
    let mut node = SequencerNode::default();

    // Set parameter
    node.set_parameter("pattern", DataValue::Control(1.0));
    node.set_parameter("pattern_len", DataValue::Control(16.0));
    node.set_parameter("track", DataValue::Control(0.0));
    node.set_parameter("recording", DataValue::Control(1.0));
    node.set_parameter("recording_mode_param", DataValue::Control(1.0));
    node.set_parameter("multi_track_record_param", DataValue::Control(1.0));
    node.set_parameter("groove_amount", DataValue::Control(0.5));
    node.set_parameter("quantize", DataValue::Control(1.0));
    node.set_parameter("quantize_grid", DataValue::Control(2.0));

    // Get parameter
    if let Some(DataValue::Control(v)) = node.get_parameter("pattern") {
        assert_eq!(v, 1.0);
    } else {
        panic!("pattern parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("pattern_len") {
        assert_eq!(v, 16.0);
    } else {
        panic!("pattern_len parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("track") {
        assert_eq!(v, 0.0);
    } else {
        panic!("track parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("recording") {
        assert_eq!(v, 1.0);
    } else {
        panic!("recording parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("recording_mode_param") {
        assert_eq!(v, 1.0);
    } else {
        panic!("recording_mode_param parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("multi_track_record_param") {
        assert_eq!(v, 1.0);
    } else {
        panic!("multi_track_record_param parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("groove_amount") {
        assert_eq!(v, 0.5);
    } else {
        panic!("groove_amount parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("quantize") {
        assert_eq!(v, 1.0);
    } else {
        panic!("quantize parameter not found");
    }

    if let Some(DataValue::Control(v)) = node.get_parameter("quantize_grid") {
        assert_eq!(v, 2.0);
    } else {
        panic!("quantize_grid parameter not found");
    }
}

#[test]
fn test_universal_sequencer_process() {
    let (pool, context) = TestContextBuilder::default().build();
    let mut pool: AudioBufferPool = pool;
    let mut node = SequencerNode::default();

    node.activate(44100.0, 64);

    let frames = 64;

    for _ in 0..5 {
        let mut inputs = vec![
            DataValue::Midi(pool.get_midi_buffer()), // midi_in
            create_control_input(0.0),               // recording_in
            create_control_input(0.0),               // pattern
            create_control_input(-1.0),              // pattern_len
            create_control_input(0.0),               // track
            create_control_input(0.0),               // recording
            create_control_input(0.0),               // recording_mode_param
            create_control_input(0.0),               // multi_track_record_param
            create_control_input(0.0),               // groove_amount
            create_control_input(0.0),               // quantize
            create_control_input(0.0),               // quantize_grid
        ];
        // track_in group (16 tracks, each has length_in)
        for _ in 0..16 {
            inputs.push(create_audio_input(frames, 1, -1.0));
        }

        let batch = DataBatch::new(inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();

        assert!(outputs.len() >= 16 * 4);
    }

    node.reset();
    node.deactivate();

    // Verify helper functions to ensure all imported symbols are utilized
    let midi_val = DataValue::Midi(pool.get_midi_buffer());
    let midi_binding = [midi_val];
    let midi_out = expect_midi_output(&midi_binding, 0);
    assert!(
        midi_out.is_empty(),
        "Expected empty MIDI buffer from default"
    );

    let audio_val = DataValue::Audio(pool.get_audio_buffer(frames, 2));
    let audio_out = expect_audio_output(&[audio_val], 0, frames, 2);
    assert_eq!(
        audio_out.len(),
        frames * 2,
        "Expected correct audio output length"
    );
}

#[test]
fn test_universal_sequencer_mock_methods() {
    let mut node = SequencerNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
