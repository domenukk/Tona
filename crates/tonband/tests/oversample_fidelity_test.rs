#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{
    graph::GraphNode,
    modules::{
        amplifier::AmplifierNode,
        oversample::{OversampleFactor, OversampleNode},
    },
};

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_oversample_factor_values() {
    // Verify the OversampleFactor enum conversions.
    assert_eq!(OversampleFactor::X2.to_usize(), 2);
    assert_eq!(OversampleFactor::X4.to_usize(), 4);
    assert_eq!(OversampleFactor::X8.to_usize(), 8);

    assert_eq!(OversampleFactor::X2.to_u32(), 2);
    assert_eq!(OversampleFactor::X4.to_u32(), 4);
    assert_eq!(OversampleFactor::X8.to_u32(), 8);

    assert_eq!(OversampleFactor::X2.stages(), 1);
    assert_eq!(OversampleFactor::X4.stages(), 2);
    assert_eq!(OversampleFactor::X8.stages(), 3);
}

#[test]
fn test_oversample_x2_passthrough_amplifier() {
    // Wrap a unity-gain amplifier in OversampleNode. The output should
    // approximate the input (after upsample -> process -> downsample).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let inner = Box::new(AmplifierNode::default());
    let mut node = OversampleNode::new(inner); // 2x oversample

    let frames = 2048;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    // AmplifierNode expects: audio input, gain, pan
    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_control(1.0);
    let pan_param = harness.create_control(0.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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

    // Output length should match input
    assert_eq!(
        out_data.len(),
        frames,
        "Output should have {frames} samples, got {}",
        out_data.len()
    );

    // The signal should be similar to input (not identical due to filter effects).
    // Measure correlation.
    let analysis_start = frames / 4; // Let filter settle
    let mut input_rms = 0.0_f32;
    let mut output_rms = 0.0_f32;
    for i in analysis_start..frames {
        input_rms += input_data[i] * input_data[i];
        output_rms += out_data[i] * out_data[i];
    }
    input_rms = (input_rms / (frames - analysis_start) as f32).sqrt();
    output_rms = (output_rms / (frames - analysis_start) as f32).sqrt();

    // Output energy should be in the same ballpark as input
    assert!(
        output_rms > input_rms * 0.3,
        "Output RMS ({output_rms}) should be comparable to input ({input_rms})"
    );
    assert!(
        output_rms < input_rms * 3.0,
        "Output RMS ({output_rms}) should not be wildly different from input ({input_rms})"
    );
}

#[test]
fn test_oversample_preserves_low_frequency() {
    // A low-frequency signal should pass through the oversample chain with
    // minimal alteration.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let inner = Box::new(AmplifierNode::default());
    let mut node = OversampleNode::new(inner);

    let frames = 4096;
    let freq = 100.0; // Low frequency, well below Nyquist
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_control(1.0);
    let pan_param = harness.create_control(0.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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

    // After settling, the low-frequency signal should be well preserved.
    let settle_start = frames / 2;
    let mut max_diff = 0.0_f32;
    for i in settle_start..frames {
        let diff = (out_data[i] - input_data[i]).abs();
        max_diff = max_diff.max(diff);
    }

    assert!(
        max_diff < 0.2,
        "Low-frequency signal should be well preserved. Max difference: {max_diff}"
    );
}

#[test]
fn test_oversample_silence_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let inner = Box::new(AmplifierNode::default());
    let mut node = OversampleNode::new(inner);

    let frames = 1024;
    let input_data = vec![0.0; frames];

    let in_signal = harness.create_audio(&input_data, 1);
    let gain_param = harness.create_control(1.0);
    let pan_param = harness.create_control(0.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, gain_param, pan_param]);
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

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-5,
            "Silence input should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_oversample_latency_increases_with_factor() {
    // Higher oversample factors should report higher latency.
    let inner_x2 = Box::new(AmplifierNode::default());
    let node_x2 = OversampleNode::new(inner_x2); // X2

    let inner_x4 = Box::new(AmplifierNode::default());
    let node_x4 = OversampleNode::new_with_factor(inner_x4, OversampleFactor::X4);

    let latency_x2 = node_x2.latency_samples();
    let latency_x4 = node_x4.latency_samples();

    assert!(
        latency_x4 >= latency_x2,
        "X4 latency ({latency_x4}) should be >= X2 latency ({latency_x2})"
    );
}
