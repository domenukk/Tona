use tonband::{
    graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext, Transport},
    modules::clip_launcher::ClipLauncherNode,
};

#[test]
fn test_clip_launcher_processing() {
    let mut node = ClipLauncherNode::new(16); // 16 tracks

    let transport = Transport::default();

    let context = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &transport,
        ipc_status_queue: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        delta_time: 0.0,
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        budget_micros: 0,
        hardware_input: None,
        auto_bypass_active: false,
        budget_start_time: None,
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };

    let mut pool = AudioBufferPool::new();
    let batch = DataBatch::with_capacity_and_pool(0, &mut pool);

    // Process buffer!
    let out = node.process_buffer(batch, 512, &mut pool, &context);

    // Outputs: pattern_cv_out_N, volume_cv_out_N, length_cv_out_N (16 tracks * 3 ports = 48 outputs).
    assert_eq!(
        out.len(),
        48,
        "Clip Launcher should generate trigger and MIDI ports for each track"
    );
}
