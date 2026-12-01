#![cfg(feature = "std")]
use std::time::{Duration, Instant};

use tonband::graph::ProcessContext;

#[test]
fn test_budget_exceeded() {
    let mut ctx = ProcessContext::new(44_100.0, 2, 100); // 100 micros budget
    ctx.budget_start_time = Some(Instant::now());

    // Wait for 200 microseconds
    std::thread::sleep(Duration::from_micros(200));

    // Now it should be exceeded
    assert!(
        ctx.budget_exceeded(),
        "Budget should be exceeded after waiting"
    );
}

#[test]
fn test_budget_infinite() {
    // 0 means no budget
    let mut ctx = ProcessContext::new(44_100.0, 2, 0);
    ctx.budget_start_time = Some(Instant::now());

    std::thread::sleep(Duration::from_micros(200));

    assert!(
        !ctx.budget_exceeded(),
        "Budget 0 should mean infinite budget"
    );
}

#[test]
fn test_budget_culling_in_synth() {
    use tonband::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
        modules::PolySynthNode,
    };

    let mut synth = PolySynthNode::new(8);
    let mut pool = AudioBufferPool::new();

    // Send 8 NoteOn events to spawn 8 voices
    let mut batch = pool.get_data_batch(1);
    let mut midi_events = Vec::new();
    for i in 0..8 {
        midi_events.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i,
                velocity: 0.8,
            },
        });
    }
    batch.push(DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(
        midi_events,
    )));
    synth.handle_message(tonband::graph::GraphMessage::MidiEvent(
        batch.get(0).unwrap().as_midi().unwrap().as_vec().to_vec(),
    ));

    let mut normal_ctx = ProcessContext::new(44_100.0, 2, 1_000_000); // 1 sec budget
    normal_ctx.budget_start_time = Some(Instant::now());

    // Process block 1 with plenty of budget
    let out_normal = synth.process_buffer(pool.get_data_batch(1), 256, &mut pool, &normal_ctx);

    // We can't directly check the number of voices processed without modifying the node to expose it,
    // but we can at least assert that the node doesn't panic and we get an output batch.
    assert_ne!(out_normal.len(), 0);

    // Now trigger an emergency
    let mut emergency_ctx = ProcessContext::new(44_100.0, 2, 1); // 1 micro budget
    emergency_ctx.budget_start_time = Some(Instant::now());
    std::thread::sleep(Duration::from_micros(10));
    assert!(emergency_ctx.budget_exceeded());

    let out_emergency =
        synth.process_buffer(pool.get_data_batch(1), 256, &mut pool, &emergency_ctx);
    assert_ne!(out_emergency.len(), 0);
}
