#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::midi_cc::MidiCCNode,
};

const FRAMES: usize = 128;

/// With no MIDI input, the output should remain at the initial value (0.0).
#[test]
fn test_midi_cc_no_input_outputs_initial_value() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    // Provide empty MIDI input
    let midi_buf = harness.create_midi();
    let midi_val = DataValue::Midi(midi_buf);
    let cc_param = harness.create_control(1.0); // CC#1
    let channel_param = harness.create_control(0.0); // channel 0
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            midi_val,
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Output should be Control value at 0.0 (initial current_value)
    if let Some(val) = outputs[0].as_control() {
        assert!(
            val.abs() < 1e-5,
            "No MIDI input should output initial value 0.0; got {val}"
        );
    }
}

/// Sending a matching CC message should update the output value.
#[test]
fn test_midi_cc_matching_message_updates_value() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 1, // CC#1 (Mod Wheel)
            value: 0.5,    // Normalized 0-1
        },
    });

    let cc_param = harness.create_control(1.0); // CC#1
    let channel_param = harness.create_control(0.0); // channel 0
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let Some(val) = outputs[0].as_control() {
        assert!(
            (val - 0.5).abs() < 1e-4,
            "CC value 0.5 with range [0,1] should output 0.5; got {val}"
        );
    } else {
        panic!("Expected Control output");
    }
}

/// CC messages for a different controller number should be ignored.
#[test]
fn test_midi_cc_wrong_controller_ignored() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 7, // Volume, not CC#1
            value: 0.8,
        },
    });

    let cc_param = harness.create_control(1.0); // Listening for CC#1
    let channel_param = harness.create_control(0.0);
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let Some(val) = outputs[0].as_control() {
        assert!(
            val.abs() < 1e-5,
            "Wrong CC# should leave value at 0.0; got {val}"
        );
    }
}

/// CC messages on a different MIDI channel should be ignored (non-omni).
#[test]
fn test_midi_cc_wrong_channel_ignored() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 5, // Wrong channel
            controller: 1,
            value: 0.9,
        },
    });

    let cc_param = harness.create_control(1.0);
    let channel_param = harness.create_control(0.0); // Listening on channel 0
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let Some(val) = outputs[0].as_control() {
        assert!(
            val.abs() < 1e-5,
            "Wrong channel should leave value at 0.0; got {val}"
        );
    }
}

/// Omni mode (channel = -1) should accept CC from any channel.
#[test]
fn test_midi_cc_omni_accepts_any_channel() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 7, // arbitrary channel
            controller: 1,
            value: 0.75,
        },
    });

    let cc_param = harness.create_control(1.0);
    let channel_param = harness.create_control(-1.0); // Omni mode
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let Some(val) = outputs[0].as_control() {
        assert!(
            (val - 0.75).abs() < 1e-4,
            "Omni mode should accept CC from any channel; got {val}"
        );
    } else {
        panic!("Expected Control output");
    }
}

/// min/max range should map the 0-1 CC value to the specified range.
#[test]
fn test_midi_cc_value_mapping() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.5, // half way
        },
    });

    let cc_param = harness.create_control(1.0);
    let channel_param = harness.create_control(0.0);
    let min_param = harness.create_control(0.2);
    let max_param = harness.create_control(0.8);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Expected: 0.2 + 0.5 * (0.8 - 0.2) = 0.2 + 0.3 = 0.5
    if let Some(val) = outputs[0].as_control() {
        assert!(
            (val - 0.5).abs() < 1e-4,
            "Value 0.5 mapped to [0.2, 0.8] should give 0.5; got {val}"
        );
    } else {
        panic!("Expected Control output");
    }
}

/// Multiple CC events in one block: the last one should win.
#[test]
fn test_midi_cc_last_event_wins() {
    let mut harness = TestHarness::new().with_channels(1);

    let mut node = MidiCCNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.3,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 10,
        event: MidiEvent::ControlChange {
            channel: 0,
            controller: 1,
            value: 0.9,
        },
    });

    let cc_param = harness.create_control(1.0);
    let channel_param = harness.create_control(0.0);
    let min_param = harness.create_control(0.0);
    let max_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            cc_param,
            channel_param,
            min_param,
            max_param,
        ]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    if let Some(val) = outputs[0].as_control() {
        assert!(
            (val - 0.9).abs() < 1e-4,
            "Last CC event should win: expected 0.9, got {val}"
        );
    } else {
        panic!("Expected Control output");
    }
}
