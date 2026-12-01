use tonarack::{
    audio::graph::{DataValue, GraphNode},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::drum_machine::DrumMachineNode,
};

use crate::common::{TestContextBuilder, expect_audio_output};

#[test]
fn test_drum_machine_synthesis() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DrumMachineNode::default();
    let frames = 128; // Ensure enough frames for transient

    // Trigger Kick (Note 36) on Channel 9
    let midi_input = DataValue::Midi(audio_engine::graph::AudioBufferPool::midi_from(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note: 36,
                velocity: 0.8,
            },
        },
    ]));
    let inputs = vec![midi_input];

    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, frames, 2);

    // Should detect signal
    let max = out_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.001, "Drum Machine Kick failed to produce sound");
}
