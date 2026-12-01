use tonband::{
    GraphNode,
    buffer_pool::AudioBufferPool,
    data_model::sequencer::{FollowAction, SequencerData},
    graph::{DataBatch, ProcessContext, Transport},
    modules::sequencer::SequencerNode,
};

#[test]
fn test_sequencer_follow_actions() {
    let mut seq = SequencerNode::default();

    // Set up tracks and patterns
    // 16 tracks, 4 patterns
    let mut data = SequencerData::default();
    data.tracks[0].patterns[0].length = 16;
    data.tracks[0].patterns[0].follow_action = FollowAction::Next;

    data.tracks[0].patterns[1].length = 16;
    data.tracks[0].patterns[1].follow_action = FollowAction::Previous;

    seq.sequence_data = data;
    seq.active_track_index = 0;
    seq.current_pattern_index = 0;

    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 0,
        ..Default::default()
    };

    // 1 beat = 22_050 samples (120 BPM, 44_100 SR)
    // 16 steps = 4 beats = 88_200 samples

    let ctx = ProcessContext {
        active_take: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: 44_100.0,
        transport: &transport,
        delta_time: 0.0,
        channels: 2,
        auto_bypass_active: false,
        budget_start_time: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        budget_micros: 0,
        hardware_input: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        node_id: tonband::graph::NodeId::new(),
        status_queue: None,
        ipc_status_queue: None,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let mut pool = AudioBufferPool::new();
    seq.process_buffer(DataBatch::new(vec![]), 1024, &mut pool, &ctx);
    assert_eq!(seq.current_pattern_index, 0);

    // Advance continuously to cross the 16-step boundary
    while transport.position_samples < 88_300 {
        transport.position_samples += 1024;
        let ctx_loop = ProcessContext {
            active_take: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: 44_100.0,
            transport: &transport,
            delta_time: 0.0,
            channels: 2,
            auto_bypass_active: false,
            budget_start_time: None,
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            budget_micros: 0,
            hardware_input: None,
            parameters: &[],
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameter_registry: &[],
            node_id: tonband::graph::NodeId::new(),
            status_queue: None,
            ipc_status_queue: None,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        let mut pool = AudioBufferPool::new();
        seq.process_buffer(DataBatch::new(vec![]), 1024, &mut pool, &ctx_loop);
    }

    // FollowAction::Next should have been triggered
    assert_eq!(seq.current_pattern_index, 1);

    // Advance continuously to cross the next 16-step boundary (176_400)
    while transport.position_samples < 176_500 {
        transport.position_samples += 1024;
        let ctx_loop2 = ProcessContext {
            active_take: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: 44_100.0,
            transport: &transport,
            delta_time: 0.0,
            channels: 2,
            auto_bypass_active: false,
            budget_start_time: None,
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            budget_micros: 0,
            hardware_input: None,
            parameters: &[],
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameter_registry: &[],
            node_id: tonband::graph::NodeId::new(),
            status_queue: None,
            ipc_status_queue: None,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        let mut pool = AudioBufferPool::new();
        seq.process_buffer(DataBatch::new(vec![]), 1024, &mut pool, &ctx_loop2);
    }

    // FollowAction::Previous should have been triggered (from 1 back to 0)
    assert_eq!(seq.current_pattern_index, 0);
}
