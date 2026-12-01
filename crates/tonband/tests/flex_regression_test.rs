#![cfg(feature = "super-nodes")]

extern crate alloc;
use alloc::vec;

use tonband::{buffer_pool::*, graph::*, modules::sampler::*};

#[test]
fn test_flex_sampler_drum_mode() {
    set_allow_pool_expansion(true);
    let mut node = SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    // Create a 1-second sample with DC offset of 1.0
    let sample_data = vec![1.0; 44_100];
    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: None,
        base_bpm: None,
    });

    // Trigger note (C3 = 60)
    let mut inputs = DataBatch::new(Vec::default());
    let midi_buf = AudioBufferPool::midi_from(alloc::vec![tonband::events::TimedMidiEvent {
        timing: 0,
        event: tonband::events::MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0
        }
    }]);
    inputs.push(tonband::DataValue::Midi(midi_buf));

    // Process buffer
    let mut outputs = node.process_buffer(inputs, 1024, &mut pool, &context);
    let out_audio = outputs.pop().unwrap().into_audio().unwrap();

    let mut max_val = 0.0f32;
    for &s in out_audio.buffer.iter() {
        if s > max_val {
            max_val = s;
        }
    }

    assert!(max_val > 0.0, "Drum mode output max value is zero!");
}
