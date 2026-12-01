#![cfg(feature = "all_modules")]

use std::vec;

use tonband::{
    graph::GraphNode,
    modules::pitch_shifter::PitchShifterNode,
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

mod harness;
use harness::TestHarness;

fn test_pitch_shift(input_freq: f32, pitch_semitones: f32, expected_freq: f32) {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut ps_node = PitchShifterNode::new();

    // Configure PitchShifter params
    ps_node.set_parameter("pitch", harness.create_control(pitch_semitones));
    ps_node.set_parameter("window_size", harness.create_control(50.0));
    ps_node.set_parameter("mix", harness.create_control(1.0));

    let sample_rate = 44_100.0;
    let frames_per_block = 512;
    let total_duration_secs = 2.0;
    let total_frames = (sample_rate * total_duration_secs) as usize;
    let num_blocks = total_frames / frames_per_block;

    let mut output_samples = vec::Vec::new();

    let mut phase: f32 = 0.0;
    let phase_inc = input_freq * std::f32::consts::TAU / sample_rate;

    for _ in 0..num_blocks {
        let mut input_data = vec::Vec::with_capacity(frames_per_block);
        for _ in 0..frames_per_block {
            input_data.push(phase.sin());
            phase += phase_inc;
            if phase > std::f32::consts::TAU {
                phase -= std::f32::consts::TAU;
            }
        }

        let inputs = vec![harness.create_audio(&input_data, 1)];
        let batch = tonband::graph::DataBatch::new(inputs);
        let context = tonband::graph::ProcessContext {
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
            hardware_input: harness.hardware_input.as_ref(),
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &harness.parameter_registry,
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        let output = ps_node
            .process_buffer(batch, frames_per_block, &mut harness.pool, &context)
            .into_inner();
        let block_samples = TestHarness::get_audio_data(&output[0]);

        output_samples.extend_from_slice(&block_samples);
    }

    // Skip the first half to let the algorithm stabilize
    let start_idx = output_samples.len() / 2;
    let analysis_samples = &output_samples[start_idx..];

    let pitch = detect_pitch_yin(
        analysis_samples,
        sample_rate,
        50.0,
        1000.0,
        DEFAULT_YIN_THRESHOLD,
    );

    assert!(
        pitch.is_some(),
        "Should detect pitch for pitch shifted signal"
    );
    let detected_freq = pitch.unwrap();

    // We allow a bit of tolerance due to YIN precision and pitch shifting artifacts.
    assert!(
        (detected_freq - expected_freq).abs() < 15.0,
        "Expected ~{expected_freq}Hz, got {detected_freq}Hz (input was {input_freq}Hz, shift {pitch_semitones} st)"
    );
}

#[test]
fn test_pitch_shifter_up() {
    // 440Hz shifted up by 12 semitones should be 880Hz
    test_pitch_shift(440.0, 12.0, 880.0);
}

#[test]
fn test_pitch_shifter_down() {
    // 440Hz shifted down by 12 semitones should be 220Hz
    test_pitch_shift(440.0, -12.0, 220.0);
}

#[test]
fn test_pitch_shifter_latency() {
    let mut ps_node = PitchShifterNode::new();
    // Default window_size = 50.0 ms at 44_100 Hz -> window_samples / 2 = 1102 samples
    assert_eq!(
        ps_node.latency_samples_impl(),
        1102,
        "PitchShifterNode should report window_samples / 2 latency (1102 at 50 ms, 44.1 kHz)"
    );
    ps_node.window_size = 25.0;
    assert_eq!(
        ps_node.latency_samples_impl(),
        551,
        "PitchShifterNode should report 551 samples latency at 25 ms window, 44.1 kHz"
    );
}

#[test]
fn test_pitch_shifter_formant_preservation() {
    let mut harness_off = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut harness_on = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut ps_node_off = PitchShifterNode::new();
    ps_node_off.set_parameter("pitch", harness_off.create_control(12.0));
    ps_node_off.set_parameter("mix", harness_off.create_control(1.0));
    ps_node_off.set_parameter("formant_preserve", harness_off.create_control(0.0));

    let mut ps_node_on = PitchShifterNode::new();
    ps_node_on.set_parameter("pitch", harness_on.create_control(12.0));
    ps_node_on.set_parameter("mix", harness_on.create_control(1.0));
    ps_node_on.set_parameter("formant_preserve", harness_on.create_control(1.0));

    let frames = 2048;
    // Generate a complex signal
    let mut input_data = vec![0.0; frames];
    for (i, sample) in input_data.iter_mut().enumerate().take(frames) {
        *sample =
            (i as f32 * 0.05).sin() + (i as f32 * 0.1).sin() * 0.5 + (i as f32 * 0.2).sin() * 0.25;
    }

    let inputs_off = vec![harness_off.create_audio(&input_data, 1)];
    let batch = tonband::graph::DataBatch::new(inputs_off);
    let context = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness_off.sample_rate,
        transport: &harness_off.transport,
        delta_time: harness_off.delta_time,
        channels: harness_off.channels,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: harness_off.hardware_input.as_ref(),
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &harness_off.parameter_registry,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let output = ps_node_off
        .process_buffer(batch, frames, &mut harness_off.pool, &context)
        .into_inner();
    let out_data_off = TestHarness::get_audio_data(&output[0]);

    let inputs_on = vec![harness_on.create_audio(&input_data, 1)];
    let batch = tonband::graph::DataBatch::new(inputs_on);
    let context = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness_on.sample_rate,
        transport: &harness_on.transport,
        delta_time: harness_on.delta_time,
        channels: harness_on.channels,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: harness_on.hardware_input.as_ref(),
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &harness_on.parameter_registry,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let output = ps_node_on
        .process_buffer(batch, frames, &mut harness_on.pool, &context)
        .into_inner();
    let out_data_on = TestHarness::get_audio_data(&output[0]);

    // Calculate energy difference
    let mut diff = 0.0;
    for i in 0..frames {
        diff += (out_data_off[i] - out_data_on[i]).abs();
    }

    assert!(
        diff > 10.0,
        "Formant preservation should alter the output signal's spectral envelope"
    );
}

#[test]
fn test_pitch_shifter_fractional() {
    // 440Hz shifted up by 0.5 semitones (50 cents) should be ~452.89Hz
    test_pitch_shift(440.0, 0.5, 452.89);
}

#[test]
fn test_pitch_shifter_transient_response() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut ps_node = PitchShifterNode::new();
    ps_node.set_parameter("pitch", harness.create_control(12.0));
    ps_node.set_parameter("window_size", harness.create_control(20.0));
    ps_node.set_parameter("mix", harness.create_control(1.0));

    let frames = 2048;
    let mut input_data = vec![0.0; frames];
    input_data[100] = 1.0; // Impulse at index 100

    let inputs = vec![harness.create_audio(&input_data, 1)];
    let batch = tonband::graph::DataBatch::new(inputs);
    let context = tonband::graph::ProcessContext {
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
        hardware_input: harness.hardware_input.as_ref(),
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &harness.parameter_registry,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let output = ps_node
        .process_buffer(batch, frames, &mut harness.pool, &context)
        .into_inner();
    let out_data = TestHarness::get_audio_data(&output[0]);

    // Find the peak
    let mut max_val = 0.0;
    for &val in &out_data {
        if val.abs() > max_val {
            max_val = val.abs();
        }
    }

    assert!(max_val > 0.1, "Should have a significant response");

    // Smearing should be bounded by the 20 ms window (~882 samples).
    let window_samples = (20.0 / 1000.0) * 44_100.0;
    let end_limit = 100 + window_samples as usize + 100; // with 100 samples tolerance

    for (i, &val) in out_data.iter().enumerate().skip(end_limit) {
        assert!(
            val.abs() < 0.05,
            "Significant energy found at index {i} after transient should have decayed! Value: {val}"
        );
    }
}
