use audio_engine::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, SendConsumer},
    modules::external_midi_source::ExternalMidiSourceNode,
};

#[test]
fn test_external_midi_source_parameters() {
    let (_producer, consumer) = rtrb::RingBuffer::new(64);
    let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));

    // For a node with no parameters, it should return None and handle set gracefully
    let param = node.get_parameter("non_existent");
    assert!(param.is_none());

    node.set_parameter("non_existent", DataValue::Control(0.5));
    let param2 = node.get_parameter("non_existent");
    assert!(param2.is_none());
}

#[test]
fn test_external_midi_source_process() {
    let (mut producer, consumer) = rtrb::RingBuffer::new(64);
    let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44100.0, 2, 0);

    let frames = 64;

    // Send a MIDI event
    let event = TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    };
    producer.push(event).unwrap();

    let inputs = vec![];
    let batch = DataBatch::new(inputs);

    let mut outputs = node
        .process_buffer(batch, frames, &mut pool, &context)
        .into_inner();

    assert_eq!(outputs.len(), 1, "Expected 1 output");
    if let Some(DataValue::Midi(out_buf)) = outputs.pop() {
        let events = out_buf.as_vec();
        assert_eq!(events.len(), 1, "Expected 1 MIDI event");
        assert_eq!(events[0].timing, 10);
        if let MidiEvent::NoteOn { note, .. } = events[0].event {
            assert_eq!(note, 60);
        } else {
            panic!("Expected NoteOn event");
        }
    } else {
        panic!("Output is not MIDI");
    }
}

#[test]
fn test_external_midi_source_stubs() {
    let (_producer, consumer) = rtrb::RingBuffer::new(64);
    let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));

    // Test default stub methods
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    assert!(node.get_display_info().is_none());
}
