#![cfg(feature = "all_modules")]

use tonband::modules::nitro::NitroNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_nitro_dual_filters() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut node = NitroNode::default();

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    let mut seed = 12345u32;
    for item in &mut input_data {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *item = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }

    // Filter 1: Lowpass 1kHz, Filter 2: Highpass 5kHz, Series
    node.cutoff1 = 1000.0;
    node.type1 = 0.0; // LP
    node.cutoff2 = 5000.0;
    node.type2 = 1.0; // HP
    node.routing = 0.0; // Series

    // A 1kHz LP followed by a 5kHz HP in series should theoretically silence the output significantly.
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
    let out_data_series = TestHarness::get_audio_data(&outputs[0]);
    let energy_series: f32 = out_data_series.iter().map(|x| x * x).sum();

    // Filter 1: Lowpass 1kHz, Filter 2: Highpass 5kHz, Parallel
    node.routing = 1.0; // Parallel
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
    let out_data_parallel = TestHarness::get_audio_data(&outputs2[0]);
    let energy_parallel: f32 = out_data_parallel.iter().map(|x| x * x).sum();

    assert!(
        energy_series < energy_parallel * 0.1,
        "Series LP+HP should have much less energy than parallel LP+HP"
    );
}
