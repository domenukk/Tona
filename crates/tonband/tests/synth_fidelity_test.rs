use std::vec;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::synth::SynthNode,
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

mod harness;
use harness::TestHarness;

#[test]
fn test_synth_fidelity() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    harness.set_playing(true);

    let mut synth = SynthNode::new(8);

    // Configure params
    synth.set_parameter("cutoff", harness.create_control(20_000.0)); // Fully open
    synth.set_parameter("detune", harness.create_control(0.0));
    synth.set_parameter("resonance", harness.create_control(0.0));
    synth.set_parameter("attack", harness.create_control(0.01)); // 10ms attack
    synth.set_parameter("decay", harness.create_control(0.1));
    synth.set_parameter("sustain", harness.create_control(1.0)); // Full sustain
    synth.set_parameter("release", harness.create_control(0.1)); // 100ms release
    synth.set_parameter("osc1_waveform", harness.create_control(3.0)); // Sine wave

    let frames = 512;

    // 1. Process silence initially
    let midi_buf = harness.create_midi();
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
            &mut synth,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let initial_samples = TestHarness::get_audio_data(&outputs[0]);
    let max_val = initial_samples
        .iter()
        .copied()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(
        max_val < 1e-4,
        "Expected silence initially, got max {max_val}"
    );

    // 2. Send Note On (MIDI 60 = Middle C = ~261.63 Hz)
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    // We need to process enough frames to get past the 10ms attack envelope.
    // 10ms at 44.1kHz is 441 samples. We process 2 blocks of 512 frames.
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut synth,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Process another block for stable sine wave (use more frames for pitch detection)
    let midi_buf = harness.create_midi();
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
            &mut synth,
            batch,
            frames * 4,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    }; // 2048 frames

    let stable_samples = TestHarness::get_audio_data(&outputs[0]);

    // Validate that output is NOT silent
    let max_val = stable_samples
        .iter()
        .copied()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(
        max_val > 0.05,
        "Expected audio generation after NoteOn, got max {max_val}"
    );

    // Extract left channel for pitch detection
    let left_channel: Vec<f32> = stable_samples.chunks(2).map(|c| c[0]).collect();

    // Check pitch
    let pitch = detect_pitch_yin(&left_channel, 44_100.0, 50.0, 1000.0, DEFAULT_YIN_THRESHOLD)
        .expect("Should detect pitch");

    let expected_pitch = 261.625_58; // Frequency of MIDI 60 (C4)
    // 1% tolerance (~17 cents): catches octave errors and gross drift while
    // allowing for the short 2048-frame YIN analysis window.
    let tolerance = expected_pitch * 0.01;
    assert!(
        (pitch - expected_pitch).abs() < tolerance,
        "Detected pitch {:.2} Hz is not close to expected {:.2} Hz ({:.1} cents off)",
        pitch,
        expected_pitch,
        1200.0 * (f64::from(pitch) / f64::from(expected_pitch)).log2(),
    );

    // 3. Send Note Off
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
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
            &mut synth,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let release_start_samples = TestHarness::get_audio_data(&outputs[0]);
    let max_val = release_start_samples
        .iter()
        .copied()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(max_val > 0.01, "Expected audio during initial release");

    // 4. Process enough frames for 100ms release envelope to finish
    // 100ms = 4410 frames. We process 10 blocks of 512 = 5120 frames.
    for _ in 0..10 {
        let midi_buf = harness.create_midi();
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
            let out = tonband::graph::GraphNode::process_buffer(
                &mut synth,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner();
            harness.pool.return_data_value_vec(out);
        };
    }

    // Now it should be silent
    let midi_buf = harness.create_midi();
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
            &mut synth,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let final_samples = TestHarness::get_audio_data(&outputs[0]);

    let max_val = final_samples
        .iter()
        .copied()
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(
        max_val < 1e-4,
        "Expected silence after release, got max {max_val}"
    );
}
