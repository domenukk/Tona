use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::drum_machine::DrumMachineNode,
};

use crate::harness::TestHarness;

/// Triggering a kick drum (note 36) should produce audio.
#[test]
fn test_drum_machine_kick() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9, // GM drum channel
            note: 36,   // Kick
            velocity: 0.9,
        },
    });

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 4410);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(max > 0.0, "Kick drum should produce audio, got max={max}");
}

/// Triggering a snare (note 38) should produce audio.
#[test]
fn test_drum_machine_snare() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 38, // Snare
            velocity: 0.9,
        },
    });

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 4410);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(max > 0.0, "Snare should produce audio, got max={max}");
}

/// Triggering multiple drums simultaneously.
#[test]
fn test_drum_machine_multiple_triggers() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    // Kick + Snare + Hi-hat all at once
    for note in [36, 38, 42] {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note,
                velocity: 0.8,
            },
        });
    }

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 4410);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max > 0.0,
        "Multiple drums should produce combined output, got max={max}"
    );

    let active = dm.active_voices();
    // Active voices might be 0 if synth sounds have completed within 100ms
    // but the combined output should be non-zero
    assert!(
        max > 0.01,
        "Multiple drums should produce meaningful output, active voices={active}"
    );
}

/// Different drum notes should produce different sounds.
#[test]
fn test_drum_machine_different_sounds() {
    let mut harness = TestHarness::new();

    let mut trigger_and_measure = |note: u8| -> f32 {
        let mut dm = DrumMachineNode::default();
        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 9,
                note,
                velocity: 0.8,
            },
        });

        let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 4410);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure zero crossings as a proxy for frequency content
        let channels = 2;
        let mut crossings = 0u32;
        for i in 1..4410 {
            let prev = data[(i - 1) * channels];
            let curr = data[i * channels];
            if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
                crossings += 1;
            }
        }
        crossings as f32
    };

    let kick_crossings = trigger_and_measure(36);
    let hihat_crossings = trigger_and_measure(42);

    // Hi-hat should have more zero crossings (higher frequency content) than kick
    assert!(
        hihat_crossings > kick_crossings,
        "Hi-hat should have more high-freq content than kick: kick={kick_crossings}, hihat={hihat_crossings}"
    );
}

/// Loading a sample via `handle_message` and then triggering it.
#[test]
fn test_drum_machine_loaded_sample() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    // Create a short sine wave sample
    let sample_frames = 1000;
    let sample_data: Vec<f32> = (0..sample_frames)
        .map(|i| (i as f32 * 440.0 * 2.0 * core::f32::consts::PI / 44_100.0).sin() * 0.5)
        .collect();

    // Load it as note 36 via message
    dm.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: 36,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Trigger it
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 36,
            velocity: 0.9,
        },
    });

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max > 0.1,
        "Loaded sample playback should produce output, got max={max}"
    );
}

/// Unknown note number should produce no output.
#[test]
fn test_drum_machine_unknown_note_silent() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 127, // Not mapped to any drum
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max < 0.001,
        "Unknown note should produce no output, got max={max}"
    );
}

#[test]
fn test_drum_machine_choke_group() {
    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    // Set Pad 0 (Kick, note 36) and Pad 1 (Snare, note 38) to choke group 1
    dm.pad_chokes[0] = 1.0;
    dm.pad_chokes[1] = 1.0;

    // Trigger Kick
    let mut midi_buf1 = harness.pool.get_midi_buffer();
    midi_buf1.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 36,
            velocity: 0.8,
        },
    });

    harness.process(&mut dm, vec![DataValue::Midi(midi_buf1)], 1000);
    println!("DEBUG: active voices after kick = {}", dm.active_voices());
    assert_eq!(
        dm.active_voices(),
        1,
        "Should have 1 active voice after kick"
    );

    // Trigger Snare (should choke kick)
    let mut midi_buf2 = harness.pool.get_midi_buffer();
    midi_buf2.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 38,
            velocity: 0.8,
        },
    });

    harness.process(&mut dm, vec![DataValue::Midi(midi_buf2)], 1000);
    // Active voices should still be 1 because kick was choked!
    assert_eq!(
        dm.active_voices(),
        1,
        "Should have 1 active voice after snare (choked kick)"
    );
}

#[test]
fn test_drum_machine_slicing() {
    const MIN_EXPECTED_FRAMES: i32 = 190;
    const MAX_EXPECTED_FRAMES: i32 = 210;

    let mut harness = TestHarness::new();
    let mut dm = DrumMachineNode::default();

    // Create a sample of 1000 frames, all 1.0 to make it easy to measure length
    let sample_frames = 1000;
    let sample_data: Vec<f32> = vec![1.0; sample_frames];

    // Load it as note 36
    dm.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: 36,
        data: sample_data.into(),
        sample_rate: Some(44_100.0),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Set slice params directly on the node (set_parameter only updates the
    // serializable state, which is synced to node arrays via handle_message).
    dm.pad_slice_starts[0] = 0.5;
    dm.pad_slice_lens[0] = 0.2;

    // Trigger it
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 9,
            note: 36,
            velocity: 0.9,
        },
    });

    let outputs = harness.process(&mut dm, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count non-zero samples. Should be roughly 200 frames * channels.
    let mut non_zero_frames = 0;
    for i in 0..1000 {
        if data[i * 2] > 0.0 {
            // assuming stereo output
            non_zero_frames += 1;
        }
    }

    // It should be around 200.
    assert!(
        (MIN_EXPECTED_FRAMES..=MAX_EXPECTED_FRAMES).contains(&non_zero_frames),
        "Expected ~200 non-zero frames, got {non_zero_frames}"
    );
}
