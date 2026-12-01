#![cfg(feature = "std")]
#![cfg(not(target_arch = "wasm32"))]

#[cfg(feature = "fundsp-drums")]
#[cfg(feature = "std")]
#[test]
fn test_drum_machine_emergency_budget() {
    use std::time::{Duration, Instant};

    use tonband::{
        GraphNode,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, ProcessContext},
        modules::drum_machine::DrumMachineNode,
    };
    let mut node = DrumMachineNode::default();
    let mut pool = AudioBufferPool::new();

    // Trigger 8 voices
    let notes = [36, 38, 42, 44, 46, 39, 56, 49];

    let mut midi_buf = pool.get_midi_buffer();
    for &note in &notes {
        midi_buf.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    let mut inputs = pool.get_data_batch(1);
    inputs.push(DataValue::Midi(midi_buf));

    // Create a context with a budget and a start time in the past to trigger emergency mode
    let budget_micros = 1000;
    let start_time = Instant::now()
        .checked_sub(Duration::from_micros(900))
        .unwrap(); // 90% of budget used

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &tonband::graph::Transport::default(),
        parameters: &[],
        parameter_registry: &[],
        delta_time: 0.0,
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        budget_micros,
        hardware_input: None,
        auto_bypass_active: false,
        budget_start_time: Some(start_time),
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    let output = node.process_buffer(inputs, 512, &mut pool, &context);

    // Verify that it produced audio
    assert_eq!(output.len(), 17);
    let out_val = output.get(0).unwrap();
    if let DataValue::Audio(buf) = out_val {
        assert!(!buf.is_silent(), "Should produce audio");
    } else {
        panic!("Expected audio output");
    }
}

#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
#[test]
fn test_silence_production_amplifier() {
    use tonband::{
        GraphNode,
        graph::{AudioBufferPool, DataValue, ProcessContext},
        modules::amplifier::AmplifierNode,
    };
    let mut node = AmplifierNode::default();
    let mut pool = AudioBufferPool::new();

    // Set gain to 0.0
    node.set_parameter("gain", DataValue::Control(0.0));

    // Create input audio with non-zero values
    let mut in_buf = pool.get_audio_buffer(512, 2);
    in_buf.as_raw_mut().fill(1.0);

    let mut inputs = pool.get_data_batch(1);
    inputs.push(DataValue::Audio(in_buf));

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &tonband::graph::Transport::default(),
        parameters: &[],
        parameter_registry: &[],
        delta_time: 0.0,
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        budget_micros: 0,
        hardware_input: None,
        auto_bypass_active: false,
        budget_start_time: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    let output = node.process_buffer(inputs, 512, &mut pool, &context);

    assert_eq!(output.len(), 1);
    let out_val = output.get(0).unwrap();
    if let DataValue::Audio(buf) = out_val {
        assert!(buf.is_silent(), "Output should be silent when gain is 0");
    } else {
        panic!("Expected audio output");
    }
}
