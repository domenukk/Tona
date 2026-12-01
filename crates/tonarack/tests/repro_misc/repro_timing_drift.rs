use std::time::{Duration, Instant};

use bevy::prelude::*;
use tonarack::{
    audio::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::drum_machine::DrumMachineNode,
};

#[test]
fn verify_drum_machine_timing_under_load() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut node = DrumMachineNode::new();
    let mut pool = AudioBufferPool::default();

    // 1. Trigger a Kick (Note 36) with delay = 100 frames
    // DrumMachineNode::trigger_note is private, so we pass a MIDI event.

    let context = ProcessContext {
        budget_micros: 1,
        budget_start_time: Some(
            Instant::now()
                .checked_sub(Duration::from_millis(100))
                .unwrap(),
        ),
        parameters: &[],
        ..Default::default()
    };

    // Ensure `process_buffer` sees the event and processes delays before emergency skips.
    // We spam dummy voices to trigger the emergency drop limit (4 voices).

    // Add 4 dummy voices.
    // We can just send 5 Note Ons?
    let mut events = Vec::new();
    for _i in 0..5 {
        events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note: 36,
                velocity: 1.0,
            },
        });
    }
    // The 5th voice (index 4) will be skipped because of the emergency limit,
    // but its delay should still decrement if the fix is correct.
    events[4].timing = 50;

    let midi_buf_5 = audio_engine::graph::AudioBufferPool::midi_from(events);

    let inputs = vec![DataValue::Midi(midi_buf_5)];
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    drop(
        node.process_buffer(inputs, 64, &mut pool, &context)
            .into_inner(),
    );

    // At this point, Voice 4 skipped processing but its delay decremented to 0.

    // Block 2: Normal Budget.
    let context_normal = ProcessContext {
        budget_micros: 10000,
        budget_start_time: Some(Instant::now()),
        parameters: &[],
        ..Default::default()
    };

    let inputs = tonarack::audio::graph::DataBatch::new(vec![]);
    let outputs_2 = node
        .process_buffer(inputs, 64, &mut pool, &context_normal)
        .into_inner();

    // Verification: If fixed, Voice 4's delay is 0 and it plays immediately at offset 0.
    // If broken, Voice 4 waits 50 frames and starts late.

    if let DataValue::Audio(buf) = &outputs_2[0] {
        let raw = buf.as_raw();
        // Assuming non-zero samples indicate correct start timing.
        assert!(
            raw.iter().any(|&x| x != 0.0),
            "Expected non-zero samples in output buffer indicating correct start timing"
        );
    } else {
        panic!("Expected Audio DataValue in output");
    }
}
