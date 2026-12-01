#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::{graph::SendConsumer, modules::track_bus::TrackBusNode};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 512;

#[test]
fn test_track_bus_reads_from_consumer() {
    // The TrackBus node reads samples from a ring buffer consumer and
    // outputs them as audio.
    let (mut producer, consumer) = rtrb::RingBuffer::new(FRAMES * 4);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let send_consumer = SendConsumer(consumer);
    let mut node = TrackBusNode::new(Some(send_consumer));

    // Push known data into the ring buffer
    let expected: Vec<f32> = (0..FRAMES).map(|i| i as f32 / FRAMES as f32).collect();
    for &val in &expected {
        producer.push(val).unwrap();
    }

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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            (val - expected[i]).abs() < 1e-6,
            "Frame {i}: got {val}, expected {}",
            expected[i]
        );
    }
}

#[test]
fn test_track_bus_empty_consumer_produces_silence() {
    // When the ring buffer is empty, the output should be silence.
    let (_producer, consumer) = rtrb::RingBuffer::<f32>::new(FRAMES * 4);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let send_consumer = SendConsumer(consumer);
    let mut node = TrackBusNode::new(Some(send_consumer));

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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Empty consumer should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_track_bus_no_consumer_produces_silence() {
    // With no consumer attached, the output should be silence.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = TrackBusNode::default(); // No consumer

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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "No consumer should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_track_bus_stereo_interleaved() {
    // With 2 channels, data should be read as interleaved stereo.
    let (mut producer, consumer) = rtrb::RingBuffer::new(FRAMES * 4);

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let send_consumer = SendConsumer(consumer);
    let mut node = TrackBusNode::new(Some(send_consumer));

    // Push interleaved stereo data: L=0.5, R=-0.5 for each frame
    let expected_l = 0.5_f32;
    let expected_r = -0.5_f32;
    for _ in 0..FRAMES {
        producer.push(expected_l).unwrap();
        producer.push(expected_r).unwrap();
    }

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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, chunk) in out_data.chunks(2).enumerate().take(FRAMES) {
        let l = chunk[0];
        let r = chunk[1];
        assert!(
            (l - expected_l).abs() < 1e-6,
            "Left channel frame {i}: got {l}, expected {expected_l}"
        );
        assert!(
            (r - expected_r).abs() < 1e-6,
            "Right channel frame {i}: got {r}, expected {expected_r}"
        );
    }
}
