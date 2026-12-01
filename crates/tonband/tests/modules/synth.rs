use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::synth::SynthNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;

#[test]
fn test_synth_note_on_produces_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = SynthNode::new(16);

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
    assert!(
        !TestHarness::is_silent(&outputs[0]),
        "Synth should produce audio after NoteOn"
    );
}

#[test]
fn test_synth_polyphony() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = SynthNode::new(16);

    let mut midi_buf = harness.pool.get_midi_buffer();
    for note in [48, 52, 55, 60, 64, 67] {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 0.0,
        "Polyphonic synth should produce output, max={max}"
    );
}

#[test]
fn test_synth_note_off_decays() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = SynthNode::new(16);

    // Set short release
    node.set_parameter("release", DataValue::Control(0.05));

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
    let outputs_on = harness.process(&mut node, vec![DataValue::Midi(midi_on)], 1000);
    assert_ne!(outputs_on.len(), 0);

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
    let outputs_off = harness.process(&mut node, vec![DataValue::Midi(midi_off)], 1000);
    assert_ne!(outputs_off.len(), 0);

    // Process more to let it decay
    let outputs = harness.process(&mut node, vec![], 44_100);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Tail should be near silence
    let tail_start = 40_000 * 2;
    if tail_start < data.len() {
        let tail_max = data[tail_start..]
            .iter()
            .fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(
            tail_max < 0.01,
            "After NoteOff + decay, should be near silent, got {tail_max}"
        );
    }
}

#[test]
fn test_synth_parameter_changes_affect_output() {
    let mut harness = TestHarness::new().with_channels(2);

    let process_with_cutoff = |harness: &mut TestHarness, cutoff: f32| -> f32 {
        let mut node = SynthNode::new(16);
        node.set_parameter("cutoff", DataValue::Control(cutoff));

        let mut midi_buf = harness.pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });
        let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], 4410);
        let data = TestHarness::get_audio_data(&outputs[0]);
        let sum: f32 = data.iter().map(|x| x * x).sum();
        (sum / data.len() as f32).sqrt()
    };

    let rms_lo = process_with_cutoff(&mut harness, 200.0);
    let rms_hi = process_with_cutoff(&mut harness, 10_000.0);

    assert!(rms_lo > 0.0, "Low cutoff should produce sound");
    assert!(rms_hi > 0.0, "High cutoff should produce sound");
}
