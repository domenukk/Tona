use std::f32::consts::PI;

use tonband::{fast_math::db_to_linear, modules::compressor::CompressorNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_compressor_below_threshold() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut compressor = CompressorNode {
        thresh: -10.0,
        ratio: 4.0,
        attack: 1.0,
        release: 10.0,
        makeup: 0.0,
        auto_makeup: 0.0,
        ..Default::default()
    };

    let frames = 44_100 / 10; // 100 ms
    let mut input_data = vec![0.0; frames];
    let amplitude = db_to_linear(-15.0); // Below -10 dB threshold
    for (i, item) in input_data.iter_mut().enumerate().take(frames) {
        *item = amplitude * (2.0 * PI * 440.0 * (i as f32) / 44_100.0).sin();
    }

    let input_val = harness.create_audio(&input_data, 1);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut compressor,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&out[0]);

    // Amplitude should be practically unchanged
    let out_max = out_data.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    assert!(
        (out_max - amplitude).abs() < 1e-3,
        "Max amplitude changed: {out_max} vs {amplitude}"
    );
}

#[test]
fn test_compressor_above_threshold() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut compressor = CompressorNode {
        thresh: -20.0,
        ratio: 4.0,
        attack: 1.0,
        release: 10.0,
        makeup: 0.0,
        auto_makeup: 0.0,
        ..Default::default()
    };

    let frames = 44_100; // 1 second to let it settle
    let mut input_data = vec![0.0; frames];
    let amplitude = 1.0; // 0 dB, well above -20 dB
    for (i, item) in input_data.iter_mut().enumerate().take(frames) {
        *item = amplitude * (2.0 * PI * 440.0 * (i as f32) / 44_100.0).sin();
    }

    let input_val = harness.create_audio(&input_data, 1);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut compressor,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&out[0]);

    // Check last few frames for settled amplitude
    let settled_max = out_data[frames - 1000..]
        .iter()
        .fold(0.0f32, |a, b| a.max(b.abs()));

    // Output should be -15 dB (~0.1778): 0 dB input, -20 dB threshold, 4:1 ratio -> 5 dB overshoot.
    let expected_approx = db_to_linear(-15.0);

    assert!(
        settled_max < 0.25 && settled_max > 0.10,
        "Gain reduction not as expected. Max amplitude: {settled_max}, Expected approx: {expected_approx}"
    );
}
