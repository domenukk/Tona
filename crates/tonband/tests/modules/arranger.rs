use tonband::{
    data_model::{
        arranger::AutomationCurve,
        automation::{AutomationLane, AutomationPoint, CurveType},
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext, Transport},
    modules::ArrangerNode,
};

#[test]
fn test_arranger_node_automation_playback() {
    let mut node = ArrangerNode::default();

    // Setup a simple automation curve from 0.0 to 1.0 stretching across 1 beat
    let points = vec![
        AutomationPoint {
            position_beats: 0.0,
            value: 0.0,
            curve: CurveType::Linear,
        },
        AutomationPoint {
            position_beats: 1.0,
            value: 1.0,
            curve: CurveType::Linear,
        },
    ];
    let lane = AutomationLane {
        points,
        loop_start_idx: None,
        loop_end_idx: None,
    };

    node.state.automation_curves.push(AutomationCurve {
        node_target: NodeId::new(),
        target_param: tonband::data_model::arranger::ParameterId::Custom("Filter Cutoff".into()),
        lane,
    });

    let transport = Transport {
        playing: true,
        position: 0.5,
        ..Default::default()
    }; // Halfway through the beat!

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
        node_id: NodeId::new(),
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

    let mut pos_in = pool.get_audio_buffer(512, 1);
    pos_in.silent = false;
    let pos_raw = pos_in.as_raw_mut();
    for v in pos_raw.iter_mut() {
        *v = 0.5;
    }
    batch.push(DataValue::Audio(pos_in));

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    assert_eq!(
        out.len(),
        3,
        "Arranger node should generate 1 automation port dynamically"
    );

    let auto_buf = out.get(2).unwrap().as_audio().unwrap();
    let auto_raw = auto_buf.as_raw();

    assert!(
        (auto_raw[0] - 0.5).abs() < 1e-3,
        "Automation value was {}",
        auto_raw[0]
    );
}
