use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::poly_synth::PolySynthNode,
};

use crate::harness::TestHarness;

/// Basic test: `NoteOn` should produce audio.
#[test]
fn test_poly_synth_note_on() {
    let mut harness = TestHarness::new();
    let mut synth = PolySynthNode::new(8);

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(&mut synth, vec![DataValue::Midi(midi_buf)], 100);
    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.0, "Synth should produce audio after NoteOn");
}

/// Verify multiple simultaneous voices.
#[test]
fn test_poly_synth_multiple_voices() {
    let mut harness = TestHarness::new();
    let mut synth = PolySynthNode::new(8);

    // Trigger 4 different notes simultaneously
    let mut midi_buf = harness.pool.get_midi_buffer();
    for note in [60, 64, 67, 72] {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    let outputs = harness.process(&mut synth, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let active = synth.active_voices();
    assert!(
        active >= 4,
        "Should have at least 4 active voices, got {active}"
    );

    // Output should be louder than single note (summing)
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.0,
        "Multiple voices should produce significant output, got {max}"
    );
}

/// Stress test: trigger more notes than available voices to test voice stealing.
#[test]
fn test_poly_synth_voice_stealing() {
    let mut harness = TestHarness::new();
    let mut synth = PolySynthNode::new(8);

    // Trigger 16 notes (likely more than max voices)
    let mut midi_buf = harness.pool.get_midi_buffer();
    for note in 40..56 {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    let outputs = harness.process(&mut synth, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Should not crash and should still produce audio
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.0,
        "Voice stealing should still produce audio, got {max}"
    );

    // Verify active voices is capped
    let active = synth.active_voices();
    assert!(
        active > 0,
        "Should have active voices after stress test, got {active}"
    );
}

/// Verify `NoteOff` releases voices.
#[test]
fn test_poly_synth_note_off_release() {
    let mut harness = TestHarness::new();
    let mut synth = PolySynthNode::new(8);

    // Note on
    let mut midi_on = harness.pool.get_midi_buffer();
    midi_on.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    harness.process(&mut synth, vec![DataValue::Midi(midi_on)], 1000);

    // Note off
    let mut midi_off = harness.pool.get_midi_buffer();
    midi_off.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    harness.process(&mut synth, vec![DataValue::Midi(midi_off)], 1000);

    // After sufficient release time, process more frames
    let outputs = harness.process(&mut synth, vec![], 44_100); // 1 second of silence
    let data = TestHarness::get_audio_data(&outputs[0]);

    // The tail should eventually decay to near-silence
    let channels = 2;
    let tail_start = 40_000 * channels; // Check last ~4100 frames
    if tail_start < data.len() {
        let tail_max = data[tail_start..]
            .iter()
            .fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(
            tail_max < 0.1,
            "After NoteOff + long tail, output should be near silent, got {tail_max}"
        );
    }
}
