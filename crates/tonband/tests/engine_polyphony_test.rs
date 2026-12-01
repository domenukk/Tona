use tonband::modules::synth::SynthNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_engine_polyphony() {
    let mut harness = TestHarness::new();
    let mut synth = SynthNode::new(8);

    // Initially no active voices
    assert_eq!(
        synth.voice_mgr.voices.iter().filter(|v| v.active).count(),
        0
    );

    // Trigger 3 notes
    synth.trigger(60, 0);
    synth.trigger(64, 0);
    synth.trigger(67, 0);

    // Should have 3 active voices
    assert_eq!(
        synth.voice_mgr.voices.iter().filter(|v| v.active).count(),
        3
    );

    // Process a buffer
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
        tonband::graph::GraphNode::process_buffer(&mut synth, batch, 512, &mut harness.pool, &ctx)
            .into_inner()
    };

    // Verify output is not silent
    assert!(!TestHarness::is_silent(&outputs[0]));

    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(max_amp > 0.0 && max_amp.is_finite());
}
