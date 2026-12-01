use tonband::modules::eq::EqNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_transient_preservation_flat_eq() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = EqNode {
        low_gain: 0.0,
        peak1_gain: 0.0,
        peak2_gain: 0.0,
        high_gain: 0.0,
        ..Default::default()
    };

    let frames = 1000;
    let mut input_data = vec![0.0; frames];

    // Dirac impulse at index 100
    input_data[100] = 1.0;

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

    // A flat EQ should be perfectly transparent, the impulse should remain precisely at index 100
    // with no pre-ringing or post-ringing (since gain is 0dB, the biquad coefficients are identity).

    for (i, &val) in out_data.iter().enumerate().take(frames) {
        if i == 100 {
            assert!(
                (val - 1.0).abs() < 1e-5,
                "Impulse was degraded or scaled! Expected 1.0, got {val}"
            );
        } else {
            assert!(
                val.abs() < 1e-5,
                "Ringing detected on flat EQ at index {i}! Value: {val}"
            );
        }
    }
}

#[test]
fn test_transient_minimum_phase_no_preringing() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    // Create a sharp high-boost which will cause ringing in IIR filters
    let mut node = EqNode {
        peak1_gain: 12.0,
        peak1_freq: 5000.0,
        peak1_q: 5.0, // High Q
        ..Default::default()
    };

    let frames = 1000;
    let mut input_data = vec![0.0; frames];

    // Dirac impulse at index 100
    input_data[100] = 1.0;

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

    // Minimum phase filters MUST NOT ring before the impulse.
    // So all samples before 100 should be absolutely 0.0.
    for (i, &val) in out_data.iter().enumerate().take(100) {
        assert!(
            val.abs() < 1e-6,
            "Pre-ringing detected at index {i}! Filter is not strictly minimum-phase or causal. Value: {val}"
        );
    }

    // The impulse itself and post-ringing are expected to exist.
    assert!(
        out_data[100].abs() > 0.1,
        "Impulse failed to trigger the filter response!"
    );
}
