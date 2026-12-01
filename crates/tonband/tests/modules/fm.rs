use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::fm::FmSynthNode,
};

use crate::harness::TestHarness;

#[test]
fn test_fm_default_and_definition() {
    let node = FmSynthNode::new(8);
    let def = node.definition();
    assert!(
        !def.name.is_empty(),
        "FmSynthNode should have a non-empty name"
    );
    assert!(
        !def.inputs.is_empty(),
        "FmSynthNode should have inputs (MIDI, controls)"
    );
    assert!(
        !def.outputs.is_empty(),
        "FmSynthNode should have at least one output"
    );
}

#[test]
fn test_fm_produces_silence_without_notes() {
    let mut harness = TestHarness::new();
    let mut node = FmSynthNode::new(8);

    // Process without any MIDI — should produce silence
    let outputs = harness.process(&mut node, vec![], 512);
    assert_eq!(outputs.len(), 1, "Should produce one audio output");
    assert!(
        TestHarness::is_silent(&outputs[0]),
        "FmSynthNode should be silent without MIDI notes"
    );
}

#[test]
fn test_fm_produces_audio_on_note_on() {
    let mut harness = TestHarness::new();
    let mut node = FmSynthNode::new(8);

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], 1024);
    assert_eq!(outputs.len(), 1);
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(
        max_amp > 0.0,
        "FmSynthNode should produce audio after NoteOn, got max_amp={max_amp}"
    );
}

#[test]
fn test_fm_default_field_values() {
    let node = FmSynthNode::new(4);
    // Verify key default parameters from the new() constructor
    assert!(
        (node.op1_ratio - 1.0).abs() < f32::EPSILON,
        "Op1 ratio should default to 1.0"
    );
    assert!(
        (node.op1_level - 0.8).abs() < f32::EPSILON,
        "Op1 level should default to 0.8"
    );
    assert!(
        (node.fm_depth - 1.0).abs() < f32::EPSILON,
        "FM depth should default to 1.0"
    );
    assert_eq!(node.voice_mgr.max_voices, 4, "Should have 4 logical voices");
    assert_eq!(
        node.voice_mgr.voices.len(),
        4 + tonband::modules::fm::STEAL_HEADROOM_VOICES,
        "Pool should include +4 steal-headroom slots"
    );
    assert!(node.carriers[0], "Carrier 1 should be enabled by default");
    assert!(!node.carriers[1], "Carrier 2 should be disabled by default");
}
