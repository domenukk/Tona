#![cfg(test)]
use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{DataValue, ProcessContext, Transport, node::GraphNode},
    modules::live_looper::LiveLooperNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_buffer_recording_boundaries() {
    let mut looper = LiveLooperNode::default();
    looper.base_buffer = vec![0.0; 100];

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut ctx = ProcessContext::new(44_100.0, 2, 0);
    ctx.transport = &transport;
    ctx.channels = 2;

    looper.record = 1.0;

    let mut in_buf = pool.get_audio_buffer(50, 2);
    in_buf.as_raw_mut().fill(1.0);

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(in_buf));

    let out_batch = looper.process_buffer(batch, 50, &mut pool, &ctx);
    out_batch.return_to_pool(&mut pool);

    // Filling the 50-frame (100-sample stereo) buffer must clamp recording cleanly
    // and auto-transition into playing mode without wrapping and overwriting frame 0.
    assert_eq!(looper.loop_length, 50);
    assert!(!looper.is_recording);
    assert!(looper.is_playing);
    assert_eq!(looper.write_cursor, 0);

    for (idx, &val) in looper.base_buffer.iter().enumerate() {
        assert_eq!(val, 1.0, "base_buffer[{idx}] should hold recorded sample");
    }
}

#[test]
fn test_overdub_mixing() {
    let mut looper = LiveLooperNode::default();
    looper.base_buffer = vec![0.0; 100];

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut ctx = ProcessContext::new(44_100.0, 2, 0);
    ctx.transport = &transport;
    ctx.channels = 2;

    looper.record = 1.0;
    let mut in_buf = pool.get_audio_buffer(10, 2);
    in_buf.as_raw_mut().fill(1.0);

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(in_buf));

    let out_batch = looper.process_buffer(batch, 10, &mut pool, &ctx);
    out_batch.return_to_pool(&mut pool);

    looper.record = 0.0;
    let mut dummy_buf = pool.get_audio_buffer(1, 2);
    dummy_buf.as_raw_mut().fill(0.0);

    let mut batch2 = pool.get_data_batch(1);
    batch2.push(DataValue::Audio(dummy_buf));

    let out_batch2 = looper.process_buffer(batch2, 1, &mut pool, &ctx);
    out_batch2.return_to_pool(&mut pool);

    assert_eq!(looper.loop_length, 10);

    looper.is_playing = true;
    looper.record = 1.0;
    looper.overdub = 0.5;
    looper.decay = 0.1;

    looper.read_cursor = 0.0;

    let mut in_buf2 = pool.get_audio_buffer(5, 2);
    in_buf2.as_raw_mut().fill(2.0);

    let mut batch3 = pool.get_data_batch(1);
    batch3.push(DataValue::Audio(in_buf2));

    let out_batch3 = looper.process_buffer(batch3, 5, &mut pool, &ctx);
    out_batch3.return_to_pool(&mut pool);

    // in_sample (2.0) * overdub (0.5) = 1.0
    assert_eq!(looper.layers[0][0], 1.0);
}

#[test]
fn test_sync_recording() {
    let mut looper = LiveLooperNode::default();
    looper.base_buffer = vec![0.0; 100];
    looper.quantize = 1.0;

    let mut pool = AudioBufferPool::new();
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Transport::default()
    };

    let mut ctx = ProcessContext::new(44_100.0, 2, 0);
    ctx.transport = &transport;
    ctx.channels = 2;

    looper.record = 1.0;

    let mut in_buf = pool.get_audio_buffer(10, 2);
    in_buf.as_raw_mut().fill(1.0);

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(in_buf));

    let out_batch = looper.process_buffer(batch, 10, &mut pool, &ctx);
    out_batch.return_to_pool(&mut pool);

    assert!(!looper.is_recording);
    assert!(looper.pending_record);
    assert!(looper.sync_offset.is_some());

    looper.sync_offset = Some(10);

    let mut in_buf2 = pool.get_audio_buffer(20, 2);
    in_buf2.as_raw_mut().fill(1.0);

    let mut batch2 = pool.get_data_batch(1);
    batch2.push(DataValue::Audio(in_buf2));

    let out_batch2 = looper.process_buffer(batch2, 20, &mut pool, &ctx);
    out_batch2.return_to_pool(&mut pool);

    assert!(looper.is_recording);
    assert!(!looper.pending_record);

    assert_eq!(looper.write_cursor, 22);
}

#[test]
fn test_transport_discontinuity() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut looper = LiveLooperNode::default();
    looper.quantize = 1.0;

    harness.set_playing(true);
    harness.transport.bpm = 120.0;

    let inputs = vec![
        harness.create_audio(&[1.0; 20], 2),
        harness.create_control(1.0),
    ];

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
        tonband::graph::GraphNode::process_buffer(&mut looper, batch, 10, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert_eq!(outputs.len(), 1);

    assert!(!looper.is_recording);
    assert!(looper.pending_record);

    harness.set_playing(false);

    let inputs2 = vec![
        harness.create_audio(&[1.0; 20], 2),
        harness.create_control(1.0),
    ];
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(inputs2);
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
        tonband::graph::GraphNode::process_buffer(&mut looper, batch, 10, &mut harness.pool, &ctx)
            .into_inner()
    };
    assert_eq!(outputs2.len(), 1);

    assert!(looper.is_recording);
    assert!(!looper.pending_record);
}

#[test]
fn test_crossfade_click() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut looper = LiveLooperNode::default();

    harness.set_playing(true);

    looper.base_buffer = vec![0.0; 40];
    looper.base_buffer[..20].fill(0.0);
    looper.base_buffer[20..40].fill(1.0);
    looper.loop_length = 20;
    looper.is_playing = true;
    looper.mix = 1.0;

    looper.read_cursor = 19.0;

    let inputs = vec![harness.create_audio(&[0.0; 4], 2)];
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
        tonband::graph::GraphNode::process_buffer(&mut looper, batch, 2, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert!(out_data[0] > 0.9);
    // We expect this to FAIL if crossfading is not implemented, as out_data[2] will be 0.0.
    assert!(
        out_data[2] > 0.1,
        "Expected crossfading at boundary, got {}",
        out_data[2]
    );
}
