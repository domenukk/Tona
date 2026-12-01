#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::modules::convolution::ConvolutionNode;

#[test]
fn test_convolution_fidelity_impulse_response() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);

    let block_size = 512;
    let frames = block_size;

    // Create an impulse response: a delayed pulse
    // We delay by exactly 10 samples.
    let mut ir = vec![0.0; block_size * 2]; // 2 partitions
    let delay = 10;
    ir[delay] = 0.5;

    let mut convolution = ConvolutionNode::new_with_ir(&ir);
    convolution.mix = 1.0; // 100% wet

    // Input: A single impulse at t=0
    let mut input_data = vec![0.0; frames * 2]; // interleaved stereo
    input_data[0] = 1.0; // Left channel impulse
    input_data[1] = 1.0; // Right channel impulse

    let input_buf = harness.create_audio(&input_data, 2);

    // Process block 0: We expect silence because of the block latency.
    let outputs0 = {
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
        tonband::graph::GraphNode::process_buffer(
            &mut convolution,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data0 = TestHarness::get_audio_data(&outputs0[0]);

    // Check block 0 is silent
    for val in &out_data0 {
        assert!(val.abs() < 1e-6, "Block 0 should be silent due to latency");
    }

    // Process block 1: We feed silence, and we should get the IR out.
    let silent_data = vec![0.0; frames * 2];
    let silent_buf = harness.create_audio(&silent_data, 2);
    let outputs1 = {
        let batch = tonband::graph::DataBatch::new(vec![silent_buf]);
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
            &mut convolution,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data1 = TestHarness::get_audio_data(&outputs1[0]);

    // Check block 1 for the delayed impulse
    // The peak should be at index `delay * 2` (left) and `delay * 2 + 1` (right)
    for i in 0..frames {
        let expected = if i == delay { 0.5 } else { 0.0 };
        let actual_l = out_data1[i * 2];
        let actual_r = out_data1[i * 2 + 1];

        assert!(
            (actual_l - expected).abs() < 1e-4,
            "Mismatch at frame {i} left: expected {expected}, got {actual_l}"
        );
        assert!(
            (actual_r - expected).abs() < 1e-4,
            "Mismatch at frame {i} right: expected {expected}, got {actual_r}"
        );
    }
}
