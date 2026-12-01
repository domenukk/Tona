#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::midi_utilities::NoteToFrequencyNode,
};

const SAMPLE_RATE: f32 = 44_100.0;

/// Create a MIDI `DataValue` containing the given events.
fn make_midi_input(harness: &mut TestHarness, events: Vec<TimedMidiEvent>) -> DataValue {
    let mut midi_buf = harness.create_midi();
    for event in events {
        midi_buf.as_vec_mut().push(event);
    }
    DataValue::Midi(midi_buf)
}

#[test]
fn test_note_to_frequency_a440() {
    // MIDI note 69 = A4 = 440 Hz
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    let midi_input = make_midi_input(
        &mut harness,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 1.0,
            },
        }],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Output 0 should be frequency (Hz)
    if let DataValue::Control(freq) = &outputs[0] {
        assert!(
            (*freq - 440.0).abs() < 1.0,
            "Note 69 should produce ~440 Hz, got {freq}"
        );
    } else {
        panic!(
            "Expected Control output for frequency, got {:?}",
            outputs[0]
        );
    }

    // Output 1 should be gate = 1.0 (note is on)
    if let DataValue::Control(gate) = &outputs[1] {
        assert!(
            (*gate - 1.0).abs() < 1e-6,
            "Gate should be 1.0 when note is on, got {gate}"
        );
    } else {
        panic!("Expected Control output for gate, got {:?}", outputs[1]);
    }
}

#[test]
fn test_note_to_frequency_middle_c() {
    // MIDI note 60 = C4 ≈ 261.63 Hz
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    let midi_input = make_midi_input(
        &mut harness,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let DataValue::Control(freq) = &outputs[0] {
        assert!(
            (*freq - 261.63).abs() < 1.0,
            "Note 60 should produce ~261.63 Hz, got {freq}"
        );
    } else {
        panic!("Expected Control output for frequency");
    }
}

#[test]
fn test_note_to_frequency_note_off_gate() {
    // After a NoteOn + NoteOff, the gate should be 0.0.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    let midi_input = make_midi_input(
        &mut harness,
        vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 69,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 10,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 69,
                    velocity: 0.0,
                },
            },
        ],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Gate should be 0.0 because the note was released
    if let DataValue::Control(gate) = &outputs[1] {
        assert!(
            gate.abs() < 1e-6,
            "Gate should be 0.0 after NoteOff, got {gate}"
        );
    } else {
        panic!("Expected Control output for gate");
    }
}

#[test]
fn test_note_to_frequency_note_priority() {
    // When multiple notes are held, the last note should set the frequency.
    // After releasing the last note, the previous one should become active.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    // Press note 60, then note 72
    let midi_input = make_midi_input(
        &mut harness,
        vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 5,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 72,
                    velocity: 1.0,
                },
            },
        ],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Frequency should be for note 72 (last pressed)
    if let DataValue::Control(freq) = &outputs[0] {
        // Note 72 = C5 ≈ 523.25 Hz
        assert!(
            (*freq - 523.25).abs() < 2.0,
            "Last note (72) should set freq to ~523.25 Hz, got {freq}"
        );
    } else {
        panic!("Expected Control output for frequency");
    }

    // Now release note 72
    let midi_input = make_midi_input(
        &mut harness,
        vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 72,
                velocity: 0.0,
            },
        }],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Frequency should fall back to note 60
    if let DataValue::Control(freq) = &outputs[0] {
        assert!(
            (*freq - 261.63).abs() < 1.0,
            "After releasing 72, freq should fall back to note 60 (~261.63 Hz), got {freq}"
        );
    } else {
        panic!("Expected Control output for frequency");
    }
}

#[test]
fn test_note_to_frequency_control_input() {
    // The node can also accept a Control value as a note number.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    let control_input = DataValue::Control(69.0); // Note 69 = A4

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![control_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let DataValue::Control(freq) = &outputs[0] {
        assert!(
            (*freq - 440.0).abs() < 1.0,
            "Control input 69.0 should produce ~440 Hz, got {freq}"
        );
    } else {
        panic!("Expected Control output for frequency");
    }
}

#[test]
fn test_note_to_frequency_zero_velocity_note_off() {
    // A NoteOn with velocity 0 should act as NoteOff.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = NoteToFrequencyNode::default();
    let frames = 128;

    let midi_input = make_midi_input(
        &mut harness,
        vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 69,
                    velocity: 1.0,
                },
            },
            TimedMidiEvent {
                timing: 10,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 69,
                    velocity: 0.0, // Zero velocity = NoteOff
                },
            },
        ],
    );

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![midi_input, DataValue::None]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let DataValue::Control(gate) = &outputs[1] {
        assert!(
            gate.abs() < 1e-6,
            "Zero-velocity NoteOn should act as NoteOff. Gate={gate}"
        );
    } else {
        panic!("Expected Control output for gate");
    }
}
