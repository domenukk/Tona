mod harness;

use harness::TestHarness;
use tonband::{graph::GraphNode, modules::output::OutputNode};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

#[test]
fn test_output_passthrough() {
    // The OutputNode should pass audio through to its output port unchanged
    // (when no ring buffer producer is attached).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = OutputNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin()
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    node.set_parameter("gain", harness.create_control(1.0));
    node.set_parameter("pan", harness.create_control(0.0));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            (val - input_data[i]).abs() < 1e-6,
            "Output should pass through signal unchanged at frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_output_stereo_passthrough() {
    // Stereo signals should pass through unchanged.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = OutputNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let frame = i / 2;
            let ch = i % 2;
            let t = frame as f32 / SAMPLE_RATE;
            let base = (t * 440.0 * core::f32::consts::TAU).sin();
            if ch == 0 { base * 0.8 } else { base * 0.3 }
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 2);
    node.set_parameter("gain", harness.create_control(1.0));
    node.set_parameter("pan", harness.create_control(0.0));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate().take(FRAMES * 2) {
        assert!(
            (val - input_data[i]).abs() < 1e-6,
            "Stereo output should pass through at sample {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_output_with_ring_buffer() {
    // When a ring buffer producer is attached, the output node should write
    // audio data to it AND pass through to the output port.
    let (producer, mut consumer) = rtrb::RingBuffer::new(FRAMES * 2);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = OutputNode::new(Some(producer));

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    node.set_parameter("gain", harness.create_control(1.0));
    node.set_parameter("pan", harness.create_control(0.0));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check passthrough
    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            (val - input_data[i]).abs() < 1e-6,
            "Output should pass through at frame {i}"
        );
    }

    // Check ring buffer received the data
    let available = consumer.slots();
    assert_eq!(
        available, FRAMES,
        "Ring buffer should have {FRAMES} samples, has {available}"
    );

    // Read and verify ring buffer contents
    for (i, expected) in input_data.iter().enumerate().take(FRAMES) {
        let val = consumer.pop().unwrap();
        assert!(
            (val - expected).abs() < 1e-6,
            "Ring buffer sample {i}: got {val}, expected {expected}"
        );
    }
}

#[test]
fn test_output_no_input_no_output() {
    // If no input is provided, the output should produce no output.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = OutputNode::default();

    node.set_parameter("gain", harness.create_control(1.0));
    node.set_parameter("pan", harness.create_control(0.0));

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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    // When no audio input is connected, set_out is never called.
    // The output should be empty or silent.
    if !outputs.is_empty() {
        let out_data = TestHarness::get_audio_data(&outputs[0]);
        for (i, &val) in out_data.iter().enumerate() {
            assert!(
                val.abs() < 1e-6,
                "No input should mean silent output at sample {i}, got {val}"
            );
        }
    }
}
