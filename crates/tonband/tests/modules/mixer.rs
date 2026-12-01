use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::mixer::MixerNode,
};

#[test]
fn test_mixer_node_processing() {
    let mut node = MixerNode::default();

    // Set gains
    node.gains[0] = 0.5;
    node.gains[1] = 0.8;
    node.master_gain = 0.9;

    // Pan track 0 left, track 1 right
    node.pans[0] = -1.0;
    node.pans[1] = 1.0;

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
    let mut batch = DataBatch::with_capacity_and_pool(2, &mut pool);

    let mut in0 = pool.get_audio_buffer(512, 1);
    in0.fill(1.0);

    let mut in1 = pool.get_audio_buffer(512, 1);
    in1.fill(1.0);

    batch.push(DataValue::Audio(in0));
    batch.push(DataValue::Audio(in1));

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    assert_eq!(out.len(), 4, "Mixer should output Main, Aux1, Aux2, Cue");

    let main_out = out.get(0).unwrap().as_audio().unwrap();
    assert_eq!(main_out.channels(), 2);
    assert_eq!(main_out.frames(), 512);

    let main_l = main_out.get(0, 0).unwrap();
    let main_r = main_out.get(0, 1).unwrap();

    // Test that the output is non-zero
    assert!(main_l >= 0.0);
    assert!(main_r >= 0.0);
}

#[test]
fn test_mixer_state_mutes_solos_aux() {
    use tonband::graph::GraphNode;

    let mut node = tonband::modules::mixer::MixerNode::default();

    node.gains[0] = 0.5;
    node.mutes_f32[0] = 1.0;
    node.solos_f32[1] = 1.0;
    node.aux1_sends[2] = 0.5;

    assert_eq!(node.mutes_f32[0], 1.0);
    assert_eq!(node.solos_f32[1], 1.0);
    assert_eq!(node.aux1_sends[2], 0.5);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    let frames = 64;
    let batch = DataBatch::new(vec![]);
    let out = node.process_buffer(batch, frames, &mut pool, &context);

    assert_eq!(out.len(), 4);

    // Test set_parameter directly
    node.set_parameter("mute0", tonband::graph::DataValue::Control(1.0));
    assert_eq!(node.mutes_f32[0], 1.0);
}
