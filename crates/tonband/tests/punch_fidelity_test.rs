#![cfg(feature = "all_modules")]

use tonband::modules::punch::PunchNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_punch_saturation_and_filter() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut node = PunchNode::default();

    // Test 1: Lowpass filter effect
    // We send a 10kHz sine wave and set cutoff to 1kHz
    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    let freq = 10_000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin();
    }

    node.cutoff = 1000.0;
    node.res = 0.5;
    node.drive = 0.0;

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

    // Energy of 10kHz signal should be significantly attenuated by 1kHz lowpass
    let input_energy: f32 = input_data.iter().map(|x| x * x).sum();
    let output_energy: f32 = out_data.iter().map(|x| x * x).sum();

    assert!(
        output_energy < input_energy * 0.1,
        "Punch should attenuate high frequencies"
    );

    // Test 2: Saturation drive
    node.cutoff = 20_000.0; // Open filter fully
    node.drive = 5.0; // Heavy drive

    // Send a 1kHz sine
    let freq2 = 1000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq2 * core::f32::consts::TAU).sin();
    }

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

    let max_out = out_data2.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max_out < 1.5, "Saturation should clip output");
}
