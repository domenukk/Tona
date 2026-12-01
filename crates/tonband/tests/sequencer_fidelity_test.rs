use tonband::{
    data_model::sequencer::{NoteEvent, Pattern},
    events::MidiEvent,
    graph::DataValue,
    modules::sequencer::SequencerNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_sequencer_timing_and_midi_emission() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut seq = SequencerNode::new();

    // Configure SequencerNode
    seq.track_count = 1;
    seq.default_steps = 16;

    // Resize tracks in sequence_data
    seq.sequence_data.resize_tracks(1);

    // Get pattern 0 for track 0
    let mut pattern = Pattern {
        length: 16,
        time_division: 1.0,
        ..Default::default()
    };

    // Add note at step 0, duration 1.0 step
    pattern.notes.push(NoteEvent {
        step: 0.0,
        trigger: true,
        note: 60,
        duration: 1.0,
        velocity: 1.0,
        ..Default::default()
    });

    // Add note at step 2, duration 2.0 steps
    pattern.notes.push(NoteEvent {
        step: 2.0,
        trigger: true,
        note: 64,
        duration: 2.0,
        velocity: 0.8,
        ..Default::default()
    });

    seq.sequence_data.tracks[0].patterns[0] = pattern;

    harness.set_playing(true);
    // At 120 BPM, 1 beat = 0.5s = 22_050 samples.
    // 1 step (16th note) = 0.25 beats = 5512.5 samples.
    harness.transport.bpm = 120.0;

    // We'll process in chunks of 128 samples and track exactly when we see MIDI events.
    let mut frame_count = 0;

    let mut note_on_60_seen = false;
    let mut note_off_60_seen = false;
    let mut note_on_64_seen = false;
    let mut note_off_64_seen = false;

    let samples_per_step = 5512.5;

    for _ in 0..1000 {
        let chunk_size = 128;
        let inputs = vec![];

        let outputs = harness.process(&mut seq, inputs, chunk_size);

        // The first output is `midi_out_0`
        if let DataValue::Midi(midi_buf) = &outputs[0] {
            for timed_event in midi_buf.as_ref() {
                let exact_sample = frame_count + timed_event.timing as usize;

                match timed_event.event {
                    MidiEvent::NoteOn { note: 60, .. } => {
                        assert_eq!(exact_sample, 0, "Note 60 On should be exactly at sample 0");
                        note_on_60_seen = true;
                    }
                    MidiEvent::NoteOff { note: 60, .. } => {
                        // Duration 1.0 step -> ~5512 samples
                        let expected = samples_per_step as usize;
                        assert!(
                            (exact_sample as isize - expected as isize).abs() <= 200,
                            "Note 60 Off should be at step 1"
                        );
                        note_off_60_seen = true;
                    }
                    MidiEvent::NoteOn { note: 64, .. } => {
                        // Step 2.0 -> ~11_025 samples
                        let expected = (samples_per_step * 2.0) as usize;
                        assert!(
                            (exact_sample as isize - expected as isize).abs() <= 200,
                            "Note 64 On should be at step 2"
                        );
                        note_on_64_seen = true;
                    }
                    MidiEvent::NoteOff { note: 64, .. } => {
                        // Step 2.0 + duration 2.0 = step 4.0 -> ~22_050 samples
                        let expected = (samples_per_step * 4.0) as usize;
                        assert!(
                            (exact_sample as isize - expected as isize).abs() <= 200,
                            "Note 64 Off should be at step 4"
                        );
                        note_off_64_seen = true;
                    }
                    _ => {}
                }
            }
        }

        frame_count += chunk_size;
        if frame_count > 25_000 {
            break;
        }
    }

    assert!(note_on_60_seen, "Note 60 On not seen");
    assert!(note_off_60_seen, "Note 60 Off not seen");
    assert!(note_on_64_seen, "Note 64 On not seen");
    assert!(note_off_64_seen, "Note 64 Off not seen");
}
