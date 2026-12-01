use tonband::{
    AudioBufferPool, MidiEvent, TimedMidiEvent, graph::DataValue, modules::midi_cc::MidiCCNode,
};

use crate::harness::TestHarness;

/// Tests that the `MidiCCNode` updates its value when it receives a matching CC message.
#[test]
fn test_midi_cc_process() {
    let mut harness = TestHarness::new();
    let mut node = MidiCCNode {
        cc: 1.0,
        channel: 0.0,
        min: 0.0,
        max: 1.0,
        ..Default::default()
    };

    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.5,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![event]);
    let inputs = vec![DataValue::Midi(midi_buf)];

    let outputs = harness.process(&mut node, inputs, 100);
    assert_eq!(outputs.len(), 1);

    if let DataValue::Control(v) = outputs[0] {
        assert!((v - 0.5).abs() < 1e-5);
    } else {
        panic!("Expected Control value");
    }
}

/// Tests that the `MidiCCNode` ignores messages on other channels if not in Omni mode (-1).
#[test]
fn test_midi_cc_wrong_channel() {
    let mut harness = TestHarness::new();
    let mut node = MidiCCNode {
        cc: 1.0,
        channel: 0.0,
        current_value: 0.0,
        ..Default::default()
    };

    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 1, // Channel 2
            controller: 1,
            value: 0.5,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![event]);
    let inputs = vec![DataValue::Midi(midi_buf)];

    let outputs = harness.process(&mut node, inputs, 100);

    if let DataValue::Control(v) = outputs[0] {
        assert!(v.abs() < 1e-5); // Should not have changed
    } else {
        panic!("Expected Control value");
    }
}

/// Tests that the `MidiCCNode` ignores messages for other controllers.
#[test]
fn test_midi_cc_wrong_controller() {
    let mut harness = TestHarness::new();
    let mut node = MidiCCNode {
        cc: 1.0,
        channel: 0.0,
        current_value: 0.0,
        ..Default::default()
    };

    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 2, // Different controller
            value: 0.5,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![event]);
    let inputs = vec![DataValue::Midi(midi_buf)];

    let outputs = harness.process(&mut node, inputs, 100);

    if let DataValue::Control(v) = outputs[0] {
        assert!(v.abs() < 1e-5); // Should not have changed
    } else {
        panic!("Expected Control value");
    }
}

/// Tests that the `MidiCCNode` accepts all channels when in Omni mode (-1).
#[test]
fn test_midi_cc_omni_mode() {
    let mut harness = TestHarness::new();
    let mut node = MidiCCNode {
        cc: 1.0,
        channel: -1.0,
        current_value: 0.0,
        ..Default::default()
    };

    let event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 5, // Some other channel
            controller: 1,
            value: 0.7,
        },
    };

    let midi_buf = AudioBufferPool::midi_from(vec![event]);
    let inputs = vec![DataValue::Midi(midi_buf)];

    let outputs = harness.process(&mut node, inputs, 100);

    if let DataValue::Control(v) = outputs[0] {
        assert!((v - 0.7).abs() < 1e-5);
    } else {
        panic!("Expected Control value");
    }
}
