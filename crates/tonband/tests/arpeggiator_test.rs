#![cfg(feature = "std")]
#![cfg(feature = "all_modules")]

use std::time::Instant;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::arpeggiator::ArpeggiatorNode,
};

#[test]
fn test_arpeggiator_basic_up() {
    let mut node = ArpeggiatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    node.set_parameter("mode", DataValue::Control(0.0)); // ArpMode::Up
    node.set_parameter("rate", DataValue::Control(100.0)); // fast rate to trigger multiple steps
    node.set_parameter("octaves", DataValue::Control(1.0));

    // Send Note On
    let mut midi_in = pool.get_midi_buffer();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 0.8,
        },
    });

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Midi(midi_in));

    let frames = 4410; // 0.1 seconds -> 10 steps at 100Hz
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    let midi_out = outputs.get(0).unwrap().as_midi().unwrap();
    let events = midi_out.as_vec();

    // We expect some NoteOns and NoteOffs
    let mut note_ons = vec![];
    for e in events {
        if let MidiEvent::NoteOn { note, .. } = e.event {
            note_ons.push(note);
        }
    }

    assert!(note_ons.len() >= 2);
    // Since it's 'Up', it should start with 60 then 64
    assert_eq!(note_ons[0], 60);
    if note_ons.len() > 1 {
        assert_eq!(note_ons[1], 64);
    }
}

#[test]
fn test_arpeggiator_down_mode() {
    let mut node = ArpeggiatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    node.set_parameter("mode", DataValue::Control(1.0)); // Down
    node.set_parameter("rate", DataValue::Control(25.0)); // 25 Hz (within [0.1, 32.0] Hz) -> 1764 samples/step at 44.1 kHz

    // Send notes
    let mut midi_in = pool.get_midi_buffer();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    });

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Midi(midi_in));

    let outputs = node.process_buffer(inputs, 1764 * 2, &mut pool, &context);
    let events = outputs.get(0).unwrap().as_midi().unwrap().as_vec();

    let note_ons: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let MidiEvent::NoteOn { note, velocity, .. } = e.event
                && velocity > 0.0
            {
                return Some(note);
            }
            None
        })
        .collect();

    assert!(note_ons.len() >= 2);
    // Down mode: highest note first
    assert_eq!(note_ons[0], 67);
    assert_eq!(note_ons[1], 60);
}

#[test]
fn bench_arpeggiator_process() {
    let mut node = ArpeggiatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    node.set_parameter("rate", DataValue::Control(16.0));

    // Hold some notes
    let mut midi_in = pool.get_midi_buffer();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 1.0,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    });

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Midi(midi_in));
    let output = node.process_buffer(inputs, 128, &mut pool, &context);
    pool.return_data_batch(output);

    let start = Instant::now();
    for _ in 0..1000 {
        let mut in_batch = DataBatch::new(vec![]);
        in_batch.push(DataValue::Midi(pool.get_midi_buffer()));
        let output = node.process_buffer(in_batch, 128, &mut pool, &context);
        pool.return_data_batch(output);
    }
    let duration = start.elapsed();
    println!("Arpeggiator 1000x128 frames: {duration:?}");
}
