#![cfg(feature = "all_modules")]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::arpeggiator::ArpeggiatorNode,
};

mod harness;
use harness::TestHarness;

const TEST_ARP_RATE_HZ: f32 = 25.0; // Within [0.1, 32.0] Hz -> 1764 samples/step at 44.1 kHz
const SAMPLES_PER_STEP_AT_44100: usize = 1764;

fn extract_note_ons(outputs: &[DataValue]) -> Vec<u8> {
    let mut notes = vec![];
    if let Some(midi) = outputs.first().and_then(|v| v.as_midi()) {
        for ev in midi.as_vec() {
            if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                && velocity > 0.0
            {
                notes.push(note);
            }
        }
    }
    notes
}

#[test]
fn test_arpeggiator_up_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut node = ArpeggiatorNode::default();

    node.set_parameter("mode", harness.create_control(0.0)); // Up
    node.set_parameter("rate", harness.create_control(TEST_ARP_RATE_HZ)); // 25 Hz = 1764 samples/step
    node.set_parameter("gate", harness.create_control(0.5));
    node.set_parameter("octaves", harness.create_control(1.0));

    let mut midi_in = harness.create_midi();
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

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_in)]);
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
            &mut node,
            batch,
            SAMPLES_PER_STEP_AT_44100 * 4,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let notes = extract_note_ons(&outputs);

    // In 4 steps, it should play 60, 64, 67, 60
    assert_eq!(notes.len(), 4, "Expected 4 notes, got {notes:?}");
    assert_eq!(notes[0], 60);
    assert_eq!(notes[1], 64);
    assert_eq!(notes[2], 67);
    assert_eq!(notes[3], 60);
}

#[test]
fn test_arpeggiator_down_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut node = ArpeggiatorNode::default();

    node.set_parameter("mode", harness.create_control(1.0)); // Down
    node.set_parameter("rate", harness.create_control(TEST_ARP_RATE_HZ));
    node.set_parameter("gate", harness.create_control(0.5));
    node.set_parameter("octaves", harness.create_control(1.0));

    let mut midi_in = harness.create_midi();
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

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_in)]);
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
            &mut node,
            batch,
            SAMPLES_PER_STEP_AT_44100 * 4,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let notes = extract_note_ons(&outputs);

    // In 4 steps, it should play 67, 64, 60, 67
    assert_eq!(notes.len(), 4, "Expected 4 notes, got {notes:?}");
    assert_eq!(notes[0], 67);
    assert_eq!(notes[1], 64);
    assert_eq!(notes[2], 60);
    assert_eq!(notes[3], 67);
}

#[test]
fn test_arpeggiator_updown_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut node = ArpeggiatorNode::default();

    node.set_parameter("mode", harness.create_control(2.0)); // UpDown
    node.set_parameter("rate", harness.create_control(TEST_ARP_RATE_HZ));
    node.set_parameter("gate", harness.create_control(0.5));
    node.set_parameter("octaves", harness.create_control(1.0));

    let mut midi_in = harness.create_midi();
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

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_in)]);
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
            &mut node,
            batch,
            SAMPLES_PER_STEP_AT_44100 * 5,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let notes = extract_note_ons(&outputs);

    // In 5 steps, it should play 60, 64, 67, 64, 60
    assert_eq!(notes.len(), 5, "Expected 5 notes, got {notes:?}");
    assert_eq!(notes[0], 60);
    assert_eq!(notes[1], 64);
    assert_eq!(notes[2], 67);
    assert_eq!(notes[3], 64);
    assert_eq!(notes[4], 60);
}

#[test]
fn test_arpeggiator_chord_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut node = ArpeggiatorNode::default();

    node.set_parameter("mode", harness.create_control(5.0)); // Chord
    node.set_parameter("rate", harness.create_control(TEST_ARP_RATE_HZ));
    node.set_parameter("gate", harness.create_control(0.5));
    node.set_parameter("octaves", harness.create_control(1.0));

    let mut midi_in = harness.create_midi();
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

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_in)]);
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
            &mut node,
            batch,
            SAMPLES_PER_STEP_AT_44100 * 2,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let notes = extract_note_ons(&outputs);

    // In 2 steps, it should play the chord twice (6 notes)
    assert_eq!(notes.len(), 6, "Expected 6 notes, got {notes:?}");

    let step1_notes = &notes[0..3];
    assert!(step1_notes.contains(&60));
    assert!(step1_notes.contains(&64));
    assert!(step1_notes.contains(&67));

    let step2_notes = &notes[3..6];
    assert!(step2_notes.contains(&60));
    assert!(step2_notes.contains(&64));
    assert!(step2_notes.contains(&67));
}

#[test]
fn test_arpeggiator_as_played_mode() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut node = ArpeggiatorNode::default();

    node.set_parameter("mode", harness.create_control(4.0)); // AsPlayed
    node.set_parameter("rate", harness.create_control(TEST_ARP_RATE_HZ));
    node.set_parameter("gate", harness.create_control(0.5));
    node.set_parameter("octaves", harness.create_control(1.0));

    let mut midi_in = harness.create_midi();
    // Play 67 first, then 60, then 64
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 1, // Add slight timing difference to ensure order
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    midi_in.as_vec_mut().push(TimedMidiEvent {
        timing: 2,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 1.0,
        },
    });

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![DataValue::Midi(midi_in)]);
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
            &mut node,
            batch,
            SAMPLES_PER_STEP_AT_44100 * 4,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let notes = extract_note_ons(&outputs);

    // In 4 steps, it should play 67, 60, 64, 67
    assert_eq!(notes.len(), 4, "Expected 4 notes, got {notes:?}");
    assert_eq!(notes[0], 67);
    assert_eq!(notes[1], 60);
    assert_eq!(notes[2], 64);
    assert_eq!(notes[3], 67);
}
