mod harness;
use harness::TestHarness;
use tonband::{graph::GraphNode, modules::compressor::CompressorNode};

#[test]
fn test_compressor_zero_values_stability() {
    let mut harness = TestHarness::new();
    let mut comp = CompressorNode::default();

    // Set edge case parameters
    comp.set_parameter("attack", harness.create_control(0.0));
    comp.set_parameter("release", harness.create_control(0.0));
    comp.set_parameter("ratio", harness.create_control(0.0));
    comp.set_parameter("thresh", harness.create_control(-20.0));

    // Input: Full scale signal
    let input_data = vec![1.0; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    // Process - should not crash or produce NaN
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
        tonband::graph::GraphNode::process_buffer(&mut comp, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in data.iter().enumerate() {
        assert!(val.is_finite(), "NaN or Inf at sample {i}");
    }
}

#[test]
fn test_compressor_extreme_ratio() {
    let mut harness = TestHarness::new();
    let mut comp = CompressorNode::default();

    // Ratio 1000:1 (limiting)
    comp.set_parameter("ratio", harness.create_control(1000.0));
    comp.set_parameter("thresh", harness.create_control(-20.0));
    comp.set_parameter("attack", harness.create_control(1.0));

    let input_data = vec![1.0; 100];
    let input_buf = harness.create_audio(&input_data, 1);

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
        tonband::graph::GraphNode::process_buffer(&mut comp, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let data = TestHarness::get_audio_data(&outputs[0]);

    for &val in &data {
        assert!(
            val.abs() <= 1.0,
            "Compressor boosted signal above 1.0 despite limiting"
        );
    }
}
