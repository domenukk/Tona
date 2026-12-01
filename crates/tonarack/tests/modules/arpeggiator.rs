use tonarack::{
    audio::graph::{DataValue, GraphNode},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::arpeggiator::ArpeggiatorNode,
};

use crate::common::{TestContextBuilder, create_control_input, expect_midi_output};

const fn create_note(note: u8, timing: u32) -> TimedMidiEvent {
    TimedMidiEvent {
        timing,
        event: MidiEvent::NoteOn {
            channel: 0,
            note,
            velocity: 1.0,
        },
    }
}

#[test]
fn test_arpeggiator_parameters() {
    let mut node = ArpeggiatorNode::default();

    // Test parameter setting
    node.set_parameter("rate", DataValue::Control(16.0));
    node.set_parameter("gate", DataValue::Control(0.5));
    node.set_parameter("mode", DataValue::Control(2.0)); // UpDown

    // Test parameter getting
    let rate = node.get_parameter("rate").unwrap().as_control().unwrap();
    assert_eq!(rate, 16.0);

    let gate = node.get_parameter("gate").unwrap().as_control().unwrap();
    assert_eq!(gate, 0.5);

    let mode = node.get_parameter("mode").unwrap().as_control().unwrap();
    assert_eq!(mode, 2.0);
}

#[test]
fn test_arpeggiator_generation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ArpeggiatorNode {
        sample_rate: context.sample_rate as f32,
        ..Default::default()
    };
    let frames = 128;

    // Hold a chord C E G (60, 64, 67)
    let events = vec![create_note(60, 0), create_note(64, 0), create_note(67, 0)];

    let inputs = vec![
        DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(events)),
        create_control_input(8.0), // Rate (8Hz)
        create_control_input(0.5), // Gate
        create_control_input(0.0), // Mode (Up)
        create_control_input(1.0), // Octaves
        create_control_input(0.0), // Swing
        create_control_input(1.0), // Chance
        create_control_input(0.0), // Hold
        create_control_input(0.0), // Bypass
    ];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_events = expect_midi_output(&outputs, 0);

    assert!(!out_events.is_empty(), "Arpeggiator produced no events");
}

#[test]
fn test_arpeggiator_chord_generation() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = ArpeggiatorNode {
        sample_rate: context.sample_rate as f32,
        ..Default::default()
    };
    let frames = 256;

    // Hold a chord C E G (60, 64, 67)
    let events = vec![create_note(60, 0), create_note(64, 0), create_note(67, 0)];

    let inputs = vec![
        DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(events)),
        create_control_input(8.0), // Rate (8Hz)
        create_control_input(0.5), // Gate
        create_control_input(5.0), // Mode (Chord)
        create_control_input(2.0), // Octaves
        create_control_input(0.0), // Swing
        create_control_input(1.0), // Chance
        create_control_input(0.0), // Hold
        create_control_input(0.0), // Bypass
    ];

    // Process multiple rounds to allow the arpeggiator to trigger
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let mut all_events: Vec<tonarack::core::data_model::TimedMidiEvent> = Vec::new();
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    all_events.extend(expect_midi_output(&outputs, 0));

    // Process additional rounds with empty MIDI input to accumulate events
    for _ in 0..40 {
        let follow_inputs = vec![
            DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(vec![])),
            create_control_input(8.0),
            create_control_input(0.5),
            create_control_input(5.0),
            create_control_input(2.0),
            create_control_input(0.0),
            create_control_input(1.0),
            create_control_input(0.0),
            create_control_input(0.0),
        ];
        let batch = tonarack::audio::graph::DataBatch::new(follow_inputs);
        let outputs = node
            .process_buffer(batch, frames, &mut pool, &context)
            .into_inner();
        all_events.extend(expect_midi_output(&outputs, 0));
    }

    // In Chord mode with 3 held notes, we should see at least the 3 chord notes
    let note_on_count = all_events
        .iter()
        .filter(|e| matches!(e.event, tonarack::core::data_model::MidiEvent::NoteOn { velocity, .. } if velocity > 0.0))
        .count();
    assert!(
        note_on_count >= 3,
        "Arpeggiator should play chord notes, got {note_on_count} NoteOn events"
    );
}

#[test]
fn test_arpeggiator_mocks() {
    let mut node = ArpeggiatorNode::default();

    // Testing mock methods
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
