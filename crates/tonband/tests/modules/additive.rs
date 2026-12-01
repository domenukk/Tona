use std::{sync::Arc, time::Instant};

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::additive::{AdditiveCommand, AdditiveNode, AdditiveState},
};

use crate::harness::TestHarness;

#[test]
fn test_additive_output() {
    let mut harness = TestHarness::new();
    let mut node = AdditiveNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            note: 60,
            velocity: 1.0,
            channel: 0,
        },
    });

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], 1024);
    assert_eq!(outputs.len(), 1);

    let audio_data = TestHarness::get_audio_data(&outputs[0]);
    let max = audio_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max > 1e-6,
        "AdditiveNode should produce audio when triggered"
    );
}

#[test]
fn test_additive_mags() {
    let mut node = AdditiveNode::default();
    let mut mags = vec![0.0; 512];
    mags[1] = 1.0;
    mags[2] = 0.5;

    node.handle_message(tonband::graph::GraphMessage::Custom(Arc::new(
        AdditiveCommand::SetMagnitudes(mags.clone()),
    )));

    assert_eq!(node.magnitudes, mags);
}

#[test]
fn test_additive_parameters() {
    let mut node = AdditiveNode::default();

    node.set_parameter("tilt", tonband::graph::DataValue::Control(2.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("tilt") {
        assert_eq!(v, 2.0);
    } else {
        panic!("Failed to get tilt parameter");
    }

    // Recompute magnitudes to reflect parameter change (usually done in process)
    node.recompute_magnitudes();
    assert_eq!(node.magnitudes[1], 1.0);
    assert_eq!(node.magnitudes[2], 0.25);
}

#[test]
fn test_additive_state_serialization() {
    let state = AdditiveState {
        magnitudes: vec![1.0, 0.5, 0.25],
        mix: 0.8,
        blur: 0.2,
        attack: 0.1,
        decay: 0.2,
        sustain: 0.8,
        release: 0.5,
        inharmonicity: 0.1,
        partials_count: 100.0,
        tilt: 1.0,
        even_odd: 0.5,
        fund: 440.0,
        shimmer: 0.3,
        env_rate: 1.0,
        spread: 0.0,
        percussion: 0.25,
        gain: 0.85,
    };

    let serialized = serde_json::to_string(&state).unwrap();
    let deserialized: AdditiveState = serde_json::from_str(&serialized).unwrap();

    assert_eq!(deserialized.magnitudes, state.magnitudes);
    assert!((deserialized.gain - state.gain).abs() < f32::EPSILON);
    assert_eq!(deserialized.mix, state.mix);
    assert_eq!(deserialized.blur, state.blur);
    assert_eq!(deserialized.attack, state.attack);
    assert_eq!(deserialized.release, state.release);
    assert_eq!(deserialized.inharmonicity, state.inharmonicity);
    assert_eq!(deserialized.partials_count, state.partials_count);
    assert_eq!(deserialized.tilt, state.tilt);
    assert_eq!(deserialized.even_odd, state.even_odd);
    assert_eq!(deserialized.fund, state.fund);
    assert_eq!(deserialized.shimmer, state.shimmer);
    assert_eq!(deserialized.env_rate, state.env_rate);
    assert_eq!(deserialized.spread, state.spread);
    assert_eq!(deserialized.percussion, state.percussion);
}

#[test]
fn test_additive_note_off() {
    let mut harness = TestHarness::new();
    let mut node = AdditiveNode::default();
    node.set_parameter("release", harness.create_control(0.05));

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
    harness.process(&mut node, vec![DataValue::Midi(midi_on)], 1000);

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
    harness.process(&mut node, vec![DataValue::Midi(midi_off)], 1000);

    // After more time, should decay
    let outputs = harness.process(&mut node, vec![], 44_100);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check tail - should be near silence
    let channels = 2;
    let tail_start = 40_000 * channels;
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
fn test_additive_polyphony() {
    let mut harness = TestHarness::new();
    let mut node = AdditiveNode::default();

    let mut midi_buf = harness.pool.get_midi_buffer();
    for note in 48..64 {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    let outputs = harness.process(&mut node, vec![DataValue::Midi(midi_buf)], 1000);
    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.0, "Polyphonic Additive should produce output");
}

#[test]
fn bench_additive_synth() {
    let mut harness = TestHarness::new();
    let mut node = AdditiveNode::default();

    // Trigger max polyphony
    let mut midi_buf = harness.pool.get_midi_buffer();
    for i in 0..12 {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60 + i as u8,
                velocity: 0.8,
            },
        });
    }
    // Process once to establish voices
    harness.process(&mut node, vec![DataValue::Midi(midi_buf)], 64);

    let iters = 1000;
    let frames = 64;

    let start = Instant::now();
    for _ in 0..iters {
        harness.process(&mut node, vec![], frames);
    }
    let duration = start.elapsed();

    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(iters);
    println!("Benchmarking AdditiveNode with 12 voices...");
    println!("{iters} blocks processed in {duration:?}");
    println!("Average time per 64-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / f64::from(frames as u32)
    );
}
