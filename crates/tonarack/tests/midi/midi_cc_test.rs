use tonarack::{
    audio::graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::midi_cc::MidiCCNode,
};

#[test]
fn test_midi_cc_extraction() {
    let mut node = MidiCCNode::default();
    // Default CC is 1 (Mod Wheel), Channel 1 (0)

    let context = ProcessContext::default(); // Uses default transport etc.

    // 1. Test Matching CC
    let mut pool = tonarack::audio::graph::AudioBufferPool::new();

    let mut midi_buf = pool.get_midi_buffer();
    {
        let vec = midi_buf.as_vec_mut();
        vec.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 1,
                value: 64.0 / 127.0, // Mid point (normalized)
            },
        });
    }

    let inputs = vec![DataValue::Midi(midi_buf)];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    if let DataValue::Control(val) = outputs[0] {
        assert!(
            (val - 0.5039).abs() < 0.001,
            "Value should be approx 0.5 (64/127), got {val}"
        );
    } else {
        panic!("Expected Control output");
    }

    // 2. Test Ignore Wrong CC
    let mut midi_buf = pool.get_midi_buffer();
    {
        let vec = midi_buf.as_vec_mut();
        vec.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0,
                controller: 2, // Wrong CC
                value: 127.0 / 127.0,
            },
        });
    }

    let inputs = vec![DataValue::Midi(midi_buf)];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    if let DataValue::Control(val) = outputs[0] {
        assert!(
            (val - 0.5039).abs() < 0.001,
            "Value should NOT change, got {val}"
        );
    }

    // 3. Test Ignore Wrong Channel
    // Set channel to 1
    node.set_parameter("channel", DataValue::Control(1.0)); // Channel 2

    let mut midi_buf = pool.get_midi_buffer();
    {
        let vec = midi_buf.as_vec_mut();
        vec.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::ControlChange {
                channel: 0, // Channel 1
                controller: 1,
                value: 127.0 / 127.0,
            },
        });
    }

    let inputs = vec![DataValue::Midi(midi_buf)];
    let inputs = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, 128, &mut pool, &context)
        .into_inner();

    if let DataValue::Control(val) = outputs[0] {
        assert!(
            (val - 0.5039).abs() < 0.001,
            "Value should NOT change (wrong channel), got {val}"
        );
    }
}
