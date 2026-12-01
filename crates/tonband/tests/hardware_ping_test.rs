#![cfg(test)]
#![cfg(feature = "all_modules")]

use tonband::{
    dsp::mtdm::{MtdmStatus, synthesize_frame},
    graph::GraphNode,
    modules::hardware_ping::HardwarePingNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_hardware_ping_latency_measurement() {
    const SAMPLE_RATE: f32 = 48_000.0;
    const FRAMES: usize = 128;
    const TARGET_DELAY: usize = 298;

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut ping_node = HardwarePingNode::default();
    ping_node.activate(f64::from(SAMPLE_RATE), FRAMES);

    let mut loopback = vec![0.0_f32; TARGET_DELAY];
    let mut cursor = 0usize;

    for block_idx in 0..300usize {
        let mut hw_in_data = vec![0.0_f32; FRAMES];
        for sample in &mut hw_in_data {
            *sample = loopback[cursor];
            cursor = (cursor + 1) % TARGET_DELAY;
        }

        let input = harness.create_audio(&vec![0.0; FRAMES], 1);
        let hw_in = harness.create_audio(&hw_in_data, 1);
        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![input, hw_in]);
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
            GraphNode::process_buffer(&mut ping_node, batch, FRAMES, &mut harness.pool, &ctx)
                .into_inner()
        };
        let hw_out = TestHarness::get_audio_data(&outputs[1]);

        if block_idx < 2 {
            let base_frame = (block_idx * FRAMES) as u64;
            for (i, &sample) in hw_out.iter().enumerate() {
                let expected = synthesize_frame(base_frame + i as u64);
                assert!(
                    (sample - expected).abs() < 1e-6,
                    "Block {block_idx} frame {i} MTDM mismatch: got {sample}, expected {expected}"
                );
            }
            assert!(ping_node.ping_sent);
        }

        let mut write_cursor = (cursor + TARGET_DELAY - (FRAMES % TARGET_DELAY)) % TARGET_DELAY;
        for sample in hw_out {
            loopback[write_cursor] = sample;
            write_cursor = (write_cursor + 1) % TARGET_DELAY;
        }
        harness.pool.return_data_value_vec(outputs);

        if ping_node.is_locked() {
            break;
        }
    }

    assert!(
        ping_node.is_locked(),
        "HardwarePingNode must converge and lock"
    );
    assert_eq!(ping_node.measurement_status, MtdmStatus::Resolved);
    assert_eq!(ping_node.latency, TARGET_DELAY as u32);
    assert_eq!(ping_node.latency_samples_impl(), TARGET_DELAY as u32);
}

#[test]
fn test_hardware_ping_passthrough() {
    let sample_rate = 48_000.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut ping_node = HardwarePingNode::default();

    let frames = 128;
    let mut in_data = vec![0.0; frames];
    in_data[10] = 0.5; // Arbitrary signal
    let in_port = harness.create_audio(&in_data, 1);
    let hw_in_empty = harness.create_audio(&vec![0.0; frames], 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_port, hw_in_empty]);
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
        GraphNode::process_buffer(&mut ping_node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out = TestHarness::get_audio_data(&outputs[0]);

    // The node should pass the `in_port` signal through to `out`.
    assert_eq!(out[10], 0.5);
    assert_eq!(out[0], 0.0);
}
