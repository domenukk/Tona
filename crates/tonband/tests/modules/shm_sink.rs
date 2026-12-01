use rtrb::RingBuffer;
use tonband::{
    graph::{DataValue, GraphNode, NodeSubsystemRole},
    io::external_worker::{ExternalSignalEvent, ExternalSignalKind},
    modules::shm_sink::ShmSinkNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;
const TEST_SAMPLE_RATE: f32 = 10_000.0;
const ENDPOINT_ID: u16 = 4;
const RING_CAPACITY: usize = 32;
const SHM_RATE_HZ: f32 = 100.0;
const SHM_TOLERANCE: f32 = 1e-6;
const CUSTOM_SHM_SEGMENT: &str = "/tona_test_shm_bus";

#[test]
fn test_shm_sink_stereo_audio_and_aux_channels() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = ShmSinkNode::new(ENDPOINT_ID, Some(prod));

    assert_eq!(node.definition().name, "ShmOut");
    assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);

    node.set_string_parameter_impl("segment", CUSTOM_SHM_SEGMENT);
    assert_eq!(node.shm_name, CUSTOM_SHM_SEGMENT);

    node.set_parameter("channels", DataValue::Control(4.0));
    node.set_parameter("rate", DataValue::Control(SHM_RATE_HZ));
    node.set_parameter("aux1", DataValue::Control(0.45));
    node.set_parameter("aux2", DataValue::Control(-0.85));

    let mut interleaved = vec![0.0f32; FRAMES * 2];
    for frame in interleaved.as_chunks_mut::<2>().0 {
        frame[0] = 0.25;
        frame[1] = -0.75;
    }
    let audio_in = harness.create_audio(&interleaved, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert_eq!(outputs.len(), 1);

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES * 2);
    assert!((out_data[0] - 0.25).abs() < SHM_TOLERANCE);
    assert!((out_data[1] - (-0.75)).abs() < SHM_TOLERANCE);

    assert_eq!(node.emitted_frames(), 1);
    let ev = cons.pop().expect("Expected SHM frame event in ring buffer");
    assert_eq!(ev.signal_kind, ExternalSignalKind::ShmFrame as u8);
    assert_eq!(ev.endpoint_id, ENDPOINT_ID);
    assert_eq!(ev.channel, 4);
    assert_eq!(ev.sample_frame, FRAMES as u64);
    assert!((ev.values[0] - 0.25).abs() < SHM_TOLERANCE);
    assert!((ev.values[1] - (-0.75)).abs() < SHM_TOLERANCE);
    assert!((ev.values[2] - 0.45).abs() < SHM_TOLERANCE);
    assert!((ev.values[3] - (-0.85)).abs() < SHM_TOLERANCE);
}

#[test]
fn test_shm_sink_mono_and_control_fallback() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(1);
    let mut node = ShmSinkNode::default();
    node.set_producer(Some(prod));
    node.set_parameter("rate", DataValue::Control(SHM_RATE_HZ));

    // Mono audio buffer replicates channel 0 into channel 1 of the SHM snapshot.
    let mono_signal = vec![0.65f32; FRAMES];
    let mono_in = harness.create_audio(&mono_signal, 1);
    let mono_outputs = harness.process(&mut node, vec![mono_in], FRAMES);
    assert_eq!(mono_outputs.len(), 1);
    let ev_mono = cons.pop().expect("Expected SHM event for mono input");
    assert!((ev_mono.values[0] - 0.65).abs() < SHM_TOLERANCE);
    assert!((ev_mono.values[1] - 0.65).abs() < SHM_TOLERANCE);

    // Control input fills passthrough buffer and both L/R SHM slots.
    let ctrl_outputs = harness.process(&mut node, vec![DataValue::Control(-0.35)], FRAMES);
    let ctrl_data = TestHarness::get_audio_data(&ctrl_outputs[0]);
    for &sample in &ctrl_data {
        assert!((sample - (-0.35)).abs() < SHM_TOLERANCE);
    }
    let ev_ctrl = cons.pop().expect("Expected SHM event for control input");
    assert!((ev_ctrl.values[0] - (-0.35)).abs() < SHM_TOLERANCE);
    assert!((ev_ctrl.values[1] - (-0.35)).abs() < SHM_TOLERANCE);

    // Empty input emits zeroed L/R values and silent passthrough.
    let empty_outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&empty_outputs[0]));
    let ev_empty = cons.pop().expect("Expected SHM event for empty input");
    assert!(ev_empty.values[0].abs() < SHM_TOLERANCE);
    assert!(ev_empty.values[1].abs() < SHM_TOLERANCE);
}

#[test]
fn test_shm_sink_cadence_and_reset() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = ShmSinkNode::new(ENDPOINT_ID, Some(prod));
    // 10 Hz at 10,000 Hz sample rate -> 1 frame every 1,000 samples.
    node.set_parameter("rate", DataValue::Control(10.0));

    node.set_bypass(true);
    assert!(node.is_bypassed());
    node.set_bypass(false);
    assert!(!node.is_bypassed());

    for _ in 0..3 {
        let out = harness.process(&mut node, vec![DataValue::Control(0.5)], 300);
        assert_eq!(out.len(), 1);
    }
    assert_eq!(node.emitted_frames(), 0);
    assert_eq!(cons.slots(), 0);

    let fourth_out = harness.process(&mut node, vec![DataValue::Control(0.5)], 200);
    assert_eq!(fourth_out.len(), 1);
    assert_eq!(node.emitted_frames(), 1);
    let ev = cons
        .pop()
        .expect("Expected SHM frame at 1,100-sample boundary");
    assert_eq!(ev.sample_frame, 1_100);

    node.reset();
    assert_eq!(node.emitted_frames(), 0);
}
