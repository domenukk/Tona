#![cfg(test)]

use tonband::{
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    events::MidiEvent,
};

struct DummyCmdReceiver;

impl CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_midi_clock_generation() {
    let mut state = AudioThreadState::new(2, 48_000.0);

    // Turn on playing
    state.handle_command(AudioCommand::SetTransportPlaying(true));
    state.transport.bpm = 120.0;
    state.transport.smpte_frame_rate = 24.0;

    // Process a block: 120 BPM = 2 beats/sec; 48_000 Hz, 4800 frames = 0.1s = 0.2 beats -> 4.8 clocks -> expect 4 clocks.
    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 4800 * 2]; // 4800 frames, 2 channels

    // Attach a status queue to capture the generated clock events (AudioThreadState::process clears all_midi_scratch if no queue).
    let status_queue = std::sync::Arc::new(tonband::queues::StatusQueue::new());
    state.status_queue = Some(status_queue.clone());

    state.process(&mut out_buffer, None, &dummy_rx);

    let mut clock_count = 0;
    let mut mtc_count = 0;

    while let Some(msg) = status_queue.try_receive() {
        println!("Received: {msg:?}");
        if let tonband::status::StatusUpdate::MidiEvent(evt) = msg {
            match evt.event {
                MidiEvent::Clock => clock_count += 1,
                MidiEvent::MidiTimeCode { .. } => mtc_count += 1,
                _ => {}
            }
        }
    }

    println!("clock_count: {clock_count}, mtc_count: {mtc_count}");

    // Expecting 4 MIDI clocks (0.2 beats * 24 clocks/beat = 4.8 -> 4 clocks)
    assert_eq!(clock_count, 4);

    // MTC generation: 0.1 seconds * 24 frames/sec * 4 quarter-frames/frame = 9.6 quarter frames -> expect 9 quarter frames.
    assert_eq!(mtc_count, 9);
}
