#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::chordifier::ChordifierNode,
};

#[test]
fn test_chordifier_basic_chords() {
    let mut harness = TestHarness::new();
    harness.set_playing(true);

    // Test Major, Minor, Maj7, Min7, Sus4, Power, Octave, Dim, Aug
    let test_cases = vec![
        (0.0, vec![60, 64, 67]),     // Major
        (1.0, vec![60, 63, 67]),     // Minor
        (2.0, vec![60, 64, 67, 71]), // Maj7
        (3.0, vec![60, 63, 67, 70]), // Min7
        (4.0, vec![60, 65, 67]),     // Sus4
        (5.0, vec![60, 67, 72]),     // Power
        (6.0, vec![60, 72]),         // Octave
        (7.0, vec![60, 63, 66]),     // Dim
        (8.0, vec![60, 64, 68]),     // Aug
    ];

    for (scheme_idx, expected_notes) in test_cases {
        let mut chordifier = ChordifierNode::default();
        chordifier.set_parameter("scheme", harness.create_control(scheme_idx));
        chordifier.set_parameter("inversion", harness.create_control(0.0));
        chordifier.set_parameter("strum", harness.create_control(0.0));
        chordifier.set_parameter("vel_spread", harness.create_control(0.0));
        chordifier.set_parameter("humanize", harness.create_control(0.0));

        let mut midi_in = harness.create_midi();
        midi_in.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let inputs = vec![DataValue::Midi(midi_in)];

        let mut outputs = {
            let batch = tonband::graph::DataBatch::new(inputs);
            let ctx = tonband::graph::ProcessContext {
                active_take: None,
                budget_start_time: None,
                precision: tonband::graph::context::ProcessingPrecision::F32,
                sample_rate: harness.sample_rate,
                transport: &harness.transport,
                delta_time: harness.delta_time,
                channels: harness.channels,
                node_id: tonband::graph::NodeId::default(),
                status_queue: None,
                ipc_status_queue: None,
                auto_bypass_active: false,
                budget_micros: u64::MAX,
                hardware_input: None,
                param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
                parameters: &[],
                parameter_registry: &[],
                visualizer_config: tonband::graph::context::VisualizerConfig::default(),
                realtime_safety_checks: false,
                subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
            };
            tonband::graph::GraphNode::process_buffer(
                &mut chordifier,
                batch,
                128,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        assert_eq!(outputs.len(), 1);

        let out_midi = outputs.remove(0);
        match out_midi {
            DataValue::Midi(buf) => {
                let events = buf.as_vec();
                assert_eq!(events.len(), expected_notes.len());

                let mut notes = vec![];
                for e in events {
                    match e.event {
                        MidiEvent::NoteOn { note, .. } => notes.push(note),
                        _ => panic!("Expected NoteOn"),
                    }
                }
                notes.sort_unstable();
                assert_eq!(notes, expected_notes, "Failed for scheme idx {scheme_idx}");
            }
            _ => panic!("Expected MIDI output"),
        }
    }
}

#[test]
fn test_chordifier_inversions() {
    let mut harness = TestHarness::new();
    harness.set_playing(true);

    // Test inversions on Major chord (C4=60, E4=64, G4=67). Inv 1 (64,67,72), Inv 2 (67,72,76), Inv -1 (55,60,64)
    let test_cases = vec![
        (0.0, vec![60, 64, 67]),
        (1.0, vec![64, 67, 72]),
        (2.0, vec![67, 72, 76]),
        (3.0, vec![72, 76, 79]),
        (-1.0, vec![55, 60, 64]),
        (-2.0, vec![52, 55, 60]),
        (-3.0, vec![48, 52, 55]),
    ];

    for (inversion, expected_notes) in test_cases {
        let mut chordifier = ChordifierNode::default(); // reset for each to clear state
        chordifier.set_parameter("scheme", harness.create_control(0.0));
        chordifier.set_parameter("inversion", harness.create_control(inversion));
        chordifier.set_parameter("strum", harness.create_control(0.0));
        chordifier.set_parameter("vel_spread", harness.create_control(0.0));
        chordifier.set_parameter("humanize", harness.create_control(0.0));

        let mut midi_in = harness.create_midi();
        midi_in.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let inputs = vec![DataValue::Midi(midi_in)];

        let mut outputs = {
            let batch = tonband::graph::DataBatch::new(inputs);
            let ctx = tonband::graph::ProcessContext {
                active_take: None,
                budget_start_time: None,
                precision: tonband::graph::context::ProcessingPrecision::F32,
                sample_rate: harness.sample_rate,
                transport: &harness.transport,
                delta_time: harness.delta_time,
                channels: harness.channels,
                node_id: tonband::graph::NodeId::default(),
                status_queue: None,
                ipc_status_queue: None,
                auto_bypass_active: false,
                budget_micros: u64::MAX,
                hardware_input: None,
                param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
                parameters: &[],
                parameter_registry: &[],
                visualizer_config: tonband::graph::context::VisualizerConfig::default(),
                realtime_safety_checks: false,
                subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
            };
            tonband::graph::GraphNode::process_buffer(
                &mut chordifier,
                batch,
                128,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        assert_eq!(outputs.len(), 1);

        let out_midi = outputs.remove(0);
        match out_midi {
            DataValue::Midi(buf) => {
                let events = buf.as_vec();
                assert_eq!(events.len(), expected_notes.len());

                let mut notes = vec![];
                for e in events {
                    match e.event {
                        MidiEvent::NoteOn { note, .. } => notes.push(note),
                        _ => panic!("Expected NoteOn"),
                    }
                }
                notes.sort_unstable();
                assert_eq!(notes, expected_notes, "Failed for inversion {inversion}");
            }
            _ => panic!("Expected MIDI output"),
        }
    }
}

#[test]
fn test_chordifier_note_off() {
    let mut harness = TestHarness::new();
    harness.set_playing(true);

    let mut chordifier = ChordifierNode::default();

    // 1. Note On
    let mut midi_in = harness.create_midi();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    chordifier.set_parameter("scheme", harness.create_control(0.0));
    chordifier.set_parameter("inversion", harness.create_control(0.0));
    chordifier.set_parameter("strum", harness.create_control(0.0));
    chordifier.set_parameter("vel_spread", harness.create_control(0.0));
    chordifier.set_parameter("humanize", harness.create_control(0.0));
    let inputs = vec![DataValue::Midi(midi_in)];

    let mut outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut chordifier,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let mut on_notes = vec![];
    match outputs.remove(0) {
        DataValue::Midi(buf) => {
            for e in buf.as_vec() {
                if let MidiEvent::NoteOn { note, .. } = e.event {
                    on_notes.push(note);
                }
            }
        }
        _ => panic!("Expected MIDI"),
    }
    on_notes.sort_unstable();
    assert_eq!(on_notes, vec![60, 64, 67]);

    // 2. Note Off
    let mut midi_in_off = harness.create_midi();
    midi_in_off.as_vec_mut().push(TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });

    let inputs_off = vec![DataValue::Midi(midi_in_off)];

    let mut outputs_off = {
        let batch = tonband::graph::DataBatch::new(inputs_off);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut chordifier,
            batch,
            128,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let mut off_notes = vec![];
    match outputs_off.remove(0) {
        DataValue::Midi(buf) => {
            let events = buf.as_vec();
            assert_eq!(events.len(), 3, "Should produce 3 NoteOff events");
            for e in events {
                match e.event {
                    MidiEvent::NoteOff { note, .. } => off_notes.push(note),
                    _ => panic!("Expected NoteOff"),
                }
            }
        }
        _ => panic!("Expected MIDI"),
    }
    off_notes.sort_unstable();
    assert_eq!(off_notes, vec![60, 64, 67]);
}

#[test]
fn test_chordifier_strumming() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.set_playing(true);

    let mut chordifier = ChordifierNode::default();

    // Strum ms = 100.0 ms
    // At 44.1kHz, 100ms = 4410 samples
    let strum_ms = 100.0;

    let mut midi_in = harness.create_midi();
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    chordifier.set_parameter("scheme", harness.create_control(0.0));
    chordifier.set_parameter("inversion", harness.create_control(0.0));
    chordifier.set_parameter("strum", harness.create_control(strum_ms));
    chordifier.set_parameter("vel_spread", harness.create_control(0.0));
    chordifier.set_parameter("humanize", harness.create_control(0.0));
    let inputs = vec![DataValue::Midi(midi_in)];

    let mut all_events = vec![];

    // Process blocks for strum delay (notes at 0, 4410, 8820 samples).

    // Initial process inserts the first note and queues the rest
    let mut outputs = harness.process(&mut chordifier, inputs, 128);
    extract_events(&mut outputs, &mut all_events, 0);

    for i in 1..100 {
        let empty_inputs = vec![DataValue::Midi(harness.create_midi())];
        let mut out = harness.process(&mut chordifier, empty_inputs, 128);
        extract_events(&mut out, &mut all_events, i * 128);
    }

    assert_eq!(all_events.len(), 3);

    // Check timing.
    // First note should be at frame 0
    assert_eq!(all_events[0].0, 0);
    assert_eq!(get_note(&all_events[0].1), 60); // C4

    // Second note should be around frame 4410
    // Actually the timing in our `all_events` captures absolute frame
    assert!((all_events[1].0 as i64 - 4410).abs() <= 128);
    assert_eq!(get_note(&all_events[1].1), 64); // E4

    // Third note should be around frame 8820
    assert!((all_events[2].0 as i64 - 8820).abs() <= 128);
    assert_eq!(get_note(&all_events[2].1), 67); // G4
}

fn extract_events(
    outputs: &mut Vec<DataValue>,
    all_events: &mut Vec<(u64, MidiEvent)>,
    base_frame: u64,
) {
    if outputs.is_empty() {
        return;
    }
    let val = outputs.remove(0);
    if let DataValue::Midi(buf) = val {
        for e in buf.as_vec() {
            all_events.push((base_frame + u64::from(e.timing), e.event));
        }
    }
}

fn get_note(event: &MidiEvent) -> u8 {
    match event {
        MidiEvent::NoteOn { note, .. } | MidiEvent::NoteOff { note, .. } => *note,
        _ => panic!("Expected Note event"),
    }
}
