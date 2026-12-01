use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::midi_output::MidiOutputNode,
};

#[test]
fn test_midi_output_parameters() {
    let mut node = MidiOutputNode::default();

    // Node state doesn't have parameters defined
    let result = node.get_parameter("non_existent_param");
    assert!(result.is_none());

    // Setting a parameter should not panic
    node.set_parameter("non_existent_param", DataValue::Control(1.0));

    // Still returns None
    let result2 = node.get_parameter("non_existent_param");
    assert!(result2.is_none());
}

#[test]
fn test_midi_output_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 2, 0);
    context.transport = &transport;

    let frames = 64;
    let mut node = MidiOutputNode::default();

    let event = TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    let midi_buf = AudioBufferPool::midi_from(vec![event]);

    let inputs = vec![DataValue::Midi(midi_buf)];
    let batch = DataBatch::new(inputs);

    let outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    // Outputs should be empty as MidiOutput doesn't have outputs
    assert_eq!(outputs.len(), 0, "Expected 0 outputs");

    // Check if the event was stored inside the node
    let out_events = node
        .get_midi_output_impl()
        .expect("Should have output events");
    assert_eq!(out_events.len(), 1);
    assert_eq!(out_events[0].timing, 10);
    if let MidiEvent::NoteOn { note, .. } = out_events[0].event {
        assert_eq!(note, 60);
    } else {
        panic!("Expected NoteOn event");
    }

    // Test that the events are consumed
    assert!(node.get_midi_output_impl().is_none());
}

#[test]
fn test_midi_output_mock_methods() {
    let mut node = MidiOutputNode::default();

    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    assert_eq!(node.latency_samples(), 0);
}
