#![cfg(feature = "all_modules")]

use tonband::modules::{amplifier::AmplifierNode, distortion::DistortionNode};

mod harness;
use harness::TestHarness;

fn get_magnitude(data: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = data.len();
    let mut real = 0.0;
    let mut imag = 0.0;
    let k = target_freq * n as f32 / sample_rate;
    for (i, &sample) in data.iter().enumerate() {
        let angle = -core::f32::consts::TAU * k * i as f32 / n as f32;
        real += sample * angle.cos();
        imag += sample * angle.sin();
    }
    real.hypot(imag) / (n as f32 / 2.0)
}

#[test]
fn test_thd_linear_amplifier() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = AmplifierNode {
        gain: 1.0, // Transparent
        ..Default::default()
    };

    let frames = 44_100; // 1 second
    let mut input_data = vec![0.0; frames];
    let freq = 1000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin() * 0.5; // -6 dBFS roughly
    }

    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let fundamental = get_magnitude(&out_data, 1000.0, sample_rate);
    let mut harmonic_sum_squares = 0.0;

    for i in 2..=10 {
        let harmonic_freq = 1000.0 * i as f32;
        let mag = get_magnitude(&out_data, harmonic_freq, sample_rate);
        harmonic_sum_squares += mag * mag;
    }

    let thd = harmonic_sum_squares.sqrt() / fundamental;

    assert!(
        thd < 0.0001,
        "Amplifier THD is too high: {:.6}%. Expected < 0.0001%",
        thd * 100.0
    );
}

#[test]
fn test_thd_distortion_saturation() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = DistortionNode {
        drive: 0.5, // Add some saturation
        mix: 1.0,
        ..Default::default()
    };

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    let freq = 1000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin() * 0.5;
    }

    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let fundamental = get_magnitude(&out_data, 1000.0, sample_rate);
    let mut harmonic_sum_squares = 0.0;

    for i in 2..=10 {
        let harmonic_freq = 1000.0 * i as f32;
        let mag = get_magnitude(&out_data, harmonic_freq, sample_rate);
        harmonic_sum_squares += mag * mag;
    }

    let thd = harmonic_sum_squares.sqrt() / fundamental;

    assert!(
        thd > 0.01,
        "Distortion THD is too low: {:.6}%. Expected > 1%",
        thd * 100.0
    );
}
