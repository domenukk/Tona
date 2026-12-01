use rtrb::RingBuffer;
use tonband::{
    graph::{DataValue, GraphNode, NodeSubsystemRole},
    io::external_worker::{ExternalSignalEvent, ExternalSignalKind},
    modules::dmx_out::DmxOutNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;
const TEST_SAMPLE_RATE: f32 = 4_400.0;
const ENDPOINT_ID: u16 = 7;
const TEST_UNIVERSE: f32 = 3.0;
const TEST_CHANNEL: f32 = 17.0;
const TEST_SLOTS: f32 = 4.0;
const TEST_RATE_HZ: f32 = 44.0;
const RING_CAPACITY: usize = 32;
const DMX_TOLERANCE: f32 = 1e-6;
const TARGET_HOST: &str = "10.0.0.42:6454";

#[test]
fn test_dmx_out_audio_and_control_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = DmxOutNode::default();

    assert_eq!(node.definition().name, "DmxOut");
    assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);

    let signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| 0.5 * ((i as f32) * 0.05).sin().abs())
        .collect();
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert_eq!(outputs.len(), 1);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), signal.len());
    for (actual, expected) in out_data.iter().zip(signal.iter()) {
        assert!((actual - expected).abs() < DMX_TOLERANCE);
    }

    let ctrl_outputs = harness.process(&mut node, vec![DataValue::Control(0.75)], FRAMES);
    let ctrl_data = TestHarness::get_audio_data(&ctrl_outputs[0]);
    assert_eq!(ctrl_data.len(), FRAMES * 2);
    for &sample in &ctrl_data {
        assert!((sample - 0.75).abs() < DMX_TOLERANCE);
    }
}

#[test]
fn test_dmx_out_ringbuffer_emission_and_deduplication() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = DmxOutNode::new(ENDPOINT_ID, Some(prod));

    node.set_parameter("universe", DataValue::Control(TEST_UNIVERSE));
    node.set_parameter("channel", DataValue::Control(TEST_CHANNEL));
    node.set_parameter("slot_count", DataValue::Control(TEST_SLOTS));
    node.set_parameter("rate", DataValue::Control(TEST_RATE_HZ));
    node.set_parameter("ch2", DataValue::Control(0.25));
    node.set_parameter("ch3", DataValue::Control(0.50));
    node.set_parameter("ch4", DataValue::Control(1.00));

    let outputs = harness.process(&mut node, vec![DataValue::Control(0.125)], FRAMES);
    assert_eq!(outputs.len(), 1);
    assert_eq!(node.emitted_packets(), 1);

    let ev = cons
        .pop()
        .expect("Expected DMX channel packet in ring buffer");
    assert_eq!(ev.signal_kind, ExternalSignalKind::DmxChannel as u8);
    assert_eq!(ev.endpoint_id, ENDPOINT_ID);
    assert_eq!(ev.channel, 4);
    assert_eq!(ev.param_id >> 16, TEST_UNIVERSE as u32);
    assert_eq!(ev.param_id & 0xFFFF, TEST_CHANNEL as u32);
    assert_eq!(ev.sample_frame, FRAMES as u64);
    assert!((ev.values[0] - 0.125).abs() < DMX_TOLERANCE);
    assert!((ev.values[1] - 0.25).abs() < DMX_TOLERANCE);
    assert!((ev.values[2] - 0.50).abs() < DMX_TOLERANCE);
    assert!((ev.values[3] - 1.00).abs() < DMX_TOLERANCE);

    // Repeating the same quantized 8-bit values should be deduplicated.
    let dup_outputs = harness.process(&mut node, vec![DataValue::Control(0.125)], FRAMES);
    assert_eq!(dup_outputs.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    assert_eq!(cons.slots(), 0);

    // Changing a slot value by more than 1/255 emits a new DMX frame.
    node.set_parameter("ch2", DataValue::Control(0.80));
    let updated_outputs = harness.process(&mut node, vec![DataValue::Control(0.125)], FRAMES);
    assert_eq!(updated_outputs.len(), 1);
    assert_eq!(node.emitted_packets(), 2);
    let ev2 = cons
        .pop()
        .expect("Expected second DMX packet after slot change");
    assert!((ev2.values[1] - 0.80).abs() < DMX_TOLERANCE);

    // Reset clears packet counter and deduplication cache.
    node.reset();
    assert_eq!(node.emitted_packets(), 0);
    let post_reset_outputs = harness.process(&mut node, vec![DataValue::Control(0.125)], FRAMES);
    assert_eq!(post_reset_outputs.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    assert_eq!(cons.slots(), 1);
}

#[test]
fn test_dmx_out_parameter_clamping_and_edge_cases() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = DmxOutNode::default();
    node.set_producer(Some(prod));
    node.set_string_parameter_impl("target", TARGET_HOST);
    assert_eq!(node.target_addr, TARGET_HOST);

    node.set_bypass(true);
    assert!(node.is_bypassed());
    node.set_bypass(false);
    assert!(!node.is_bypassed());

    // Out-of-bounds parameters should clamp cleanly during processing.
    node.set_parameter("universe", DataValue::Control(99_999.0));
    node.set_parameter("channel", DataValue::Control(999.0));
    node.set_parameter("slot_count", DataValue::Control(99.0));
    node.set_parameter("rate", DataValue::Control(999.0));
    node.set_parameter("ch2", DataValue::Control(-5.0));
    node.set_parameter("ch3", DataValue::Control(5.0));

    let outputs = harness.process(&mut node, vec![DataValue::Control(2.5)], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &out_data {
        assert!((sample - 1.0).abs() < DMX_TOLERANCE);
    }

    let ev = cons.pop().expect("Expected clamped DMX packet");
    assert_eq!(ev.param_id >> 16, 32767);
    assert_eq!(ev.param_id & 0xFFFF, 512);
    assert_eq!(ev.channel, 4);
    assert!((ev.values[0] - 1.0).abs() < DMX_TOLERANCE);
    assert!((ev.values[1] - 0.0).abs() < DMX_TOLERANCE);
    assert!((ev.values[2] - 1.0).abs() < DMX_TOLERANCE);

    // Empty input produces silent output buffer.
    let empty_outputs = harness.process(&mut node, vec![], FRAMES);
    assert!(TestHarness::is_silent(&empty_outputs[0]));
}
