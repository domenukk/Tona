#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::dj_stems::DjStemsNode;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;

/// Without an ONNX model, the stem separation should gracefully produce
/// zeroed output buffers for all 4 stems (vocals, drums, bass, melody).
#[test]
#[cfg(feature = "tract-onnx")]
fn test_dj_stems_no_model_outputs_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DjStemsNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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

    // All 4 stem outputs should be present and silent (model not available)
    for (stem_idx, stem_name) in ["vocals", "drums", "bass", "melody"].iter().enumerate() {
        let data = TestHarness::get_audio_data(&outputs[stem_idx]);
        let rms: f64 =
            data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / data.len().max(1) as f64;
        let rms = rms.sqrt();
        assert!(
            rms < 0.01,
            "{stem_name} stem should be silent without ONNX model; RMS = {rms}"
        );
    }
}

/// With no input audio, all stems should be silent.
#[test]
fn test_dj_stems_no_input_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DjStemsNode::default();

    // Pass an empty/zero audio input
    let input_data = vec![0.0_f32; FRAMES * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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

    // All stems should be silent
    for (stem_idx, output) in outputs.iter().enumerate().take(4) {
        let data = TestHarness::get_audio_data(output);
        assert!(
            data.iter().all(|&x| x.abs() < 1e-6),
            "Stem {stem_idx} should be silent with zero input"
        );
    }
}

/// Verify that the node produces exactly 4 output buffers (vocals, drums, bass, melody).
#[test]
fn test_dj_stems_output_count() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DjStemsNode::default();

    let input_data = vec![0.5_f32; FRAMES * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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

    assert!(
        outputs.len() >= 4,
        "DjStemsNode should produce at least 4 outputs (vocals, drums, bass, melody); got {}",
        outputs.len()
    );
}
