#![cfg(feature = "all_modules")]

use tonband::modules::tape_effect::TapeEffectNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_tape_effect_saturation_and_modulation() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut node = TapeEffectNode::default();

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    let freq = 1000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin();
    }

    // Test 1: Heavy Drive Saturation
    node.drive = 5.0;
    node.mix = 1.0;
    node.wow_depth = 0.0;
    node.flutter_depth = 0.0;

    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in]);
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

    let max_out = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_out < 1.5, "Tape saturation should clip output");

    // Test 2: Modulation (Wow/Flutter)
    node.drive = 1.0;
    node.wow_depth = 0.1;
    node.flutter_depth = 0.1;

    let audio_in2 = harness.create_audio(&input_data, 1);
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in2]);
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
    let out_data2 = TestHarness::get_audio_data(&outputs2[0]);

    // Modulated signal should not match exactly with dry signal (shifted and modulated)
    let mut sum_diff = 0.0;
    for i in 20000..30000 {
        sum_diff += (input_data[i] - out_data2[i]).abs();
    }
    assert!(
        sum_diff > 100.0,
        "Tape modulation should significantly alter the waveform"
    );
}
