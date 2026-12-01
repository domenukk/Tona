#![cfg(feature = "std")]
use std::sync::Arc;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
    offline_renderer::OfflineRenderContext,
    queues::StatusQueue,
    status::StatusUpdate,
};

#[test]
fn test_mcu_fader_movement() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let status_queue = Arc::new(StatusQueue::new());
    context.state.status_queue = Some(status_queue.clone());

    context.midi_input_node = Some(NodeId::new()); // Just need a non-none node id

    if let Some(midi_tx) = &context.midi_input {
        midi_tx
            .send(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::PitchBend {
                    channel: 3, // Channel 4 (0-based 3)
                    value: 0.5, // Mid way up from center (range -1 to 1)
                },
            })
            .unwrap();
    }

    // Render a small block to process the event
    context.render(0.01, |_| {});

    // Check status queue
    let mut found = false;
    while let Some(update) = status_queue.try_receive() {
        if let StatusUpdate::McuFaderMoved { channel, value } = update {
            assert_eq!(channel, 3);
            // value should be (0.5 + 1.0) / 2.0 = 0.75
            assert!((value - 0.75).abs() < 0.001);
            found = true;
        }
    }

    assert!(found, "McuFaderMoved event not found in status queue");
}
