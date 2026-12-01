use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::timeline::TimelineNode,
};

#[test]
fn test_timeline_node_playback_processing() {
    let mut node = TimelineNode::default();

    let transport = Transport::default();

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &transport,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        delta_time: 0.0,
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        budget_micros: 0,
        hardware_input: None,
        auto_bypass_active: false,
        budget_start_time: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    let mut pool = AudioBufferPool::new();
    let mut batch = DataBatch::with_capacity_and_pool(3, &mut pool);

    // Play trigger!
    batch.push(DataValue::Control(1.0)); // play
    batch.push(DataValue::Control(0.0)); // stop
    batch.push(DataValue::Control(0.0)); // record

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    assert!(
        node.state.playing,
        "Timeline should be playing after trigger"
    );

    let out_buf = out.get(0).unwrap();
    let audio = out_buf.as_audio().unwrap();
    let data = audio.as_raw();

    // First sample should be 0.0
    assert!((data[0] - 0.0).abs() < 1e-4);
    // Last sample should be greater than 0
    assert!(data[511] > 0.0);

    // Delta should be exactly (120/60) / 44_100
    let step = (120.0 / 60.0) / 44_100.0;
    let expected_last = step * 511.0;

    assert!((data[511] - expected_last).abs() < 1e-4);
}
