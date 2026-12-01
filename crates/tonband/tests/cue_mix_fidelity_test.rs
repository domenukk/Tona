#![cfg(feature = "all_modules")]

use tonband::{graph::DataValue, modules::cue_mix::CueMixNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_cue_mix_panning_and_silence() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = CueMixNode::default();

    let frames = 100;

    // Master: 1.0, Cue: -1.0
    let master_data = vec![1.0; frames];
    let cue_data = vec![-1.0; frames];

    // Test 1.0 (Master Only)
    node.cue_mix = 1.0;
    node.set_parameter("cue_mix", DataValue::Control(1.0));
    // Warm up smoother
    for _ in 0..44100 {
        node.smoother.process();
    }

    let master_in = harness.create_audio(&master_data, 1);
    let cue_in = harness.create_audio(&cue_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![master_in, cue_in]);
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
    assert!(
        (out_data[50] - 1.0).abs() < 1e-5,
        "Expected pure master signal, got {}",
        out_data[50]
    );

    // Test 0.0 (Cue Only)
    node.set_parameter("cue_mix", DataValue::Control(0.0));
    // Warm up smoother
    for _ in 0..44100 {
        node.smoother.process();
    }
    let master_in = harness.create_audio(&master_data, 1);
    let cue_in = harness.create_audio(&cue_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![master_in, cue_in]);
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
    assert!(
        (out_data[50] - (-1.0)).abs() < 1e-5,
        "Expected pure cue signal, got {}",
        out_data[50]
    );

    // Test 0.5 (Mix)
    node.set_parameter("cue_mix", DataValue::Control(0.5));
    for _ in 0..44100 {
        node.smoother.process();
    }
    let master_in = harness.create_audio(&master_data, 1);
    let cue_in = harness.create_audio(&cue_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![master_in, cue_in]);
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
    // 1.0 * 0.5 + -1.0 * 0.5 = 0.0
    assert!(
        (out_data[50] - 0.0).abs() < 1e-5,
        "Expected balanced mix, got {}",
        out_data[50]
    );

    // Test Silence
    let silence_data = vec![0.0; frames];
    let master_silence = harness.create_audio(&silence_data, 1);
    let cue_silence = harness.create_audio(&silence_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![master_silence, cue_silence]);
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
    assert_eq!(out_data[50], 0.0, "Expected perfect silence");
}
