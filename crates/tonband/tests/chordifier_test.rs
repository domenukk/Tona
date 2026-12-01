#![cfg(feature = "all_modules")]

mod harness;
use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::chordifier::ChordifierNode,
};

#[test]
fn test_chordifier_major_triad() {
    let mut harness = TestHarness::new();
    let mut chordifier = ChordifierNode::default();

    // Set parameters: Major Scheme (0.0), no inversion, no strum
    chordifier.set_parameter("scheme", harness.create_control(0.0));

    // Send Input: C3 (60)
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let inputs = vec![DataValue::Midi(midi_buf)];
    let outputs = {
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
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(outputs.len(), 1);
    if let DataValue::Midi(buf) = &outputs[0] {
        let events: Vec<_> = buf.iter().collect();
        let notes: Vec<u8> = events
            .iter()
            .filter_map(|e| {
                if let MidiEvent::NoteOn { note, .. } = e.event {
                    Some(note)
                } else {
                    None
                }
            })
            .collect();

        assert!(notes.contains(&60)); // Root
        assert!(notes.contains(&64)); // Maj 3rd
        assert!(notes.contains(&67)); // 5th
        assert_eq!(notes.len(), 3);
    } else {
        panic!("Output should be MIDI");
    }
}

#[test]
fn test_chordifier_strum() {
    let mut harness = TestHarness::new();
    let mut chordifier = ChordifierNode::default();

    // Set Strum to 50ms
    // 50ms at 44100Hz = 2205 samples.
    chordifier.set_parameter("strum", harness.create_control(50.0));

    // Input C3 at timing 0
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let inputs = vec![DataValue::Midi(midi_buf)];
    let outputs1 = {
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
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    // Check block 1
    if let DataValue::Midi(buf) = &outputs1[0] {
        let notes: Vec<u8> = buf
            .iter()
            .filter_map(|e| {
                if let MidiEvent::NoteOn { note, .. } = e.event {
                    Some(note)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 1, "Only first note should be in first block");
        assert_eq!(notes[0], 60);
    }

    // Process subsequent blocks until 2nd note (approx 2205 samples / 100 = 22 blocks)
    let mut found_second = false;

    for _ in 0..50 {
        let empty_in = vec![];
        let outputs = {
            let batch = tonband::graph::DataBatch::new(empty_in);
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
                100,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        if let DataValue::Midi(buf) = &outputs[0]
            && !buf.is_empty()
        {
            let notes: Vec<u8> = buf
                .iter()
                .filter_map(|e| {
                    if let MidiEvent::NoteOn { note, .. } = e.event {
                        Some(note)
                    } else {
                        None
                    }
                })
                .collect();

            if !notes.is_empty() {
                // Expect 64
                assert!(notes.contains(&64), "Should be 2nd note (64)");
                found_second = true;
                break;
            }
        }
    }
    assert!(found_second, "Should have triggered 2nd note of strum");
}

#[test]
fn test_chordifier_inversion() {
    let mut harness = TestHarness::new();
    let mut chordifier = ChordifierNode::default();

    // Inversion +1
    chordifier.set_parameter("inversion", harness.create_control(1.0));

    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let inputs = vec![DataValue::Midi(midi_buf)];
    let outputs = {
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
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    if let DataValue::Midi(buf) = &outputs[0] {
        let notes: Vec<u8> = buf
            .iter()
            .filter_map(|e| {
                if let MidiEvent::NoteOn { note, .. } = e.event {
                    Some(note)
                } else {
                    None
                }
            })
            .collect();

        assert!(notes.contains(&64));
        assert!(notes.contains(&67));
        assert!(notes.contains(&72));
        assert!(!notes.contains(&60), "Original root should be inverted up");
    }
}

#[test]
fn test_chordifier_note_off() {
    let mut harness = TestHarness::new();
    let mut chordifier = ChordifierNode::default();

    // Note On
    let mut midi_buf = harness.pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    let inputs = vec![DataValue::Midi(midi_buf)];
    {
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
        let res = tonband::graph::GraphNode::process_buffer(
            &mut chordifier,
            batch,
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        assert!(!res.is_empty(), "Note On process should return outputs");
    };

    // Note Off
    let mut midi_buf_off = harness.pool.get_midi_buffer();
    midi_buf_off.as_vec_mut().push(TimedMidiEvent {
        timing: 10,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let inputs_off = vec![DataValue::Midi(midi_buf_off)];
    let outputs_off = {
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
            100,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    if let DataValue::Midi(buf) = &outputs_off[0] {
        let off_notes: Vec<u8> = buf
            .iter()
            .filter_map(|e| {
                if let MidiEvent::NoteOff { note, .. } = e.event {
                    Some(note)
                } else {
                    None
                }
            })
            .collect();

        // Should catch all 3 notes of the triad
        assert!(off_notes.contains(&60));
        assert!(off_notes.contains(&64));
        assert!(off_notes.contains(&67));
        assert_eq!(off_notes.len(), 3);
    }
}

#[test]
fn test_chordifier_parameters() {
    let mut node = ChordifierNode::default();

    node.set_parameter("inversion", tonband::graph::DataValue::Control(2.0));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("inversion") {
        assert_eq!(v, 2.0);
    } else {
        panic!("Failed to get inversion parameter");
    }
}
