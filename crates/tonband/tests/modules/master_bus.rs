use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::master_bus::MasterBusNode,
};

#[test]
fn test_master_bus_node_processing() {
    let mut node = MasterBusNode::default();

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &tonband::graph::Transport::default(),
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
    let mut batch = DataBatch::with_capacity_and_pool(1, &mut pool);

    let mut in_buf = pool.get_audio_buffer(512, 2);
    in_buf.fill(0.5);
    batch.push(DataValue::Audio(in_buf));

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    assert_eq!(out.len(), 1, "Master Bus should output 1 buffer");
    let main_out = out.get(0).unwrap().as_audio().unwrap();
    assert_eq!(main_out.channels(), 2);

    let val = main_out.get(0, 0).unwrap();
    // Verify soft clipping / gain structure wasn't destructively altering 0.5 without cause
    assert!((val - 0.5).abs() < 0.01 || val < 0.5);
}
