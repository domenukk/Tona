use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::midi_input::MidiInputNode,
};

#[test]
fn test_midi_input_clearing_and_injection() {
    let mut node = MidiInputNode::default();
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();
    let context = ProcessContext::default();

    // 1. Verify Feedback Loop Prevention
    // Pass in a DataBatch that ALREADY has MIDI events (simulate output feed back into input)
    let mut midi_buf = pool.get_midi_buffer();
    {
        let vec = midi_buf.as_vec_mut();
        vec.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        });
    }

    // Input has 1 event
    assert_eq!(midi_buf.as_vec().len(), 1);

    let inputs = vec![DataValue::Midi(midi_buf)];
    let inputs = DataBatch::new(inputs);

    // Process
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    // Node should have 2 outputs (Out, Duplicate)
    assert_eq!(outputs.len(), 2);

    // Verify Output 0 contains the feedback event (Merging is supported)
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(
            buf.as_vec().len(),
            1,
            "Input events should be merged/passed through"
        );
    } else {
        panic!("Expected Midi output 0");
    }

    // Verify Output 1 (Duplicate) also contains it
    if let DataValue::Midi(buf) = &outputs[1] {
        assert_eq!(
            buf.as_vec().len(),
            1,
            "Input events should be merged to duplicate output"
        );
    } else {
        panic!("Expected Midi output 1");
    }

    // 2. Verify Injection (Driver/Keyboard Input)
    let injected_event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 0.8,
        },
    };

    node.handle_message(GraphMessage::MidiEvent(vec![injected_event]));

    // Pass empty inputs (or garbage, shouldn't matter)
    let inputs = DataBatch::new(vec![]);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    // Output should now contain the injected event
    if let DataValue::Midi(buf) = &outputs[0] {
        assert_eq!(buf.as_vec().len(), 1, "Expected 1 injected event");
        assert_eq!(buf.as_vec()[0].event, injected_event.event);
    } else {
        panic!("Expected Midi output");
    }

    // 3. Verify Clearing (Next Cycle)
    // Run again without injection
    let inputs = DataBatch::new(vec![]);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    if let DataValue::Midi(buf) = &outputs[0] {
        assert!(
            buf.as_vec().is_empty(),
            "Injected event should be cleared after one cycle"
        );
    }
}
