use rtrb::RingBuffer;
use tonband::{
    graph::{DataValue, GraphNode, NodeSubsystemRole},
    io::external_worker::{ExternalSignalEvent, ExternalSignalKind},
    modules::osc_out::OscOutNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 128;
const TEST_SAMPLE_RATE: f32 = 10_000.0;
const ENDPOINT_ID: u16 = 11;
const RING_CAPACITY: usize = 32;
const OSC_RATE_HZ: f32 = 100.0;
const OSC_EPSILON: f32 = 0.02;
const OSC_ARG_COUNT: f32 = 4.0;
const OSC_TOLERANCE: f32 = 1e-6;
const CUSTOM_TARGET: &str = "192.168.10.25:9001";
const CUSTOM_ADDRESS: &str = "/vibe/filter/cutoff";

#[test]
fn test_osc_out_passthrough_and_packet_emission() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = OscOutNode::new(ENDPOINT_ID, Some(prod));

    assert_eq!(node.definition().name, "OscOut");
    assert_eq!(node.subsystem_role(), NodeSubsystemRole::ExternalSignalSink);
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);

    node.set_string_parameter_impl("target", CUSTOM_TARGET);
    node.set_string_parameter_impl("address", CUSTOM_ADDRESS);
    assert_eq!(node.target_addr, CUSTOM_TARGET);
    assert_eq!(node.address_pattern, CUSTOM_ADDRESS);

    node.set_parameter("rate", DataValue::Control(OSC_RATE_HZ));
    node.set_parameter("epsilon", DataValue::Control(OSC_EPSILON));
    node.set_parameter("arg_count", DataValue::Control(OSC_ARG_COUNT));
    node.set_parameter("arg2", DataValue::Control(1.25));
    node.set_parameter("arg3", DataValue::Control(-3.5));
    node.set_parameter("arg4", DataValue::Control(42.0));

    let signal = vec![0.6f32; FRAMES * 2];
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert_eq!(outputs.len(), 1);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for &sample in &out_data {
        assert!((sample - 0.6).abs() < OSC_TOLERANCE);
    }

    assert_eq!(node.emitted_packets(), 1);
    let ev = cons.pop().expect("Expected OSC packet in ring buffer");
    assert_eq!(ev.signal_kind, ExternalSignalKind::OscFloat as u8);
    assert_eq!(ev.endpoint_id, ENDPOINT_ID);
    assert_eq!(ev.channel, 4);
    assert_eq!(ev.sample_frame, FRAMES as u64);
    assert!((ev.values[0] - 0.6).abs() < OSC_TOLERANCE);
    assert!((ev.values[1] - 1.25).abs() < OSC_TOLERANCE);
    assert!((ev.values[2] - (-3.5)).abs() < OSC_TOLERANCE);
    assert!((ev.values[3] - 42.0).abs() < OSC_TOLERANCE);
}

#[test]
fn test_osc_out_epsilon_hysteresis_and_reset() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = OscOutNode::new(ENDPOINT_ID, Some(prod));
    node.set_parameter("rate", DataValue::Control(OSC_RATE_HZ));
    node.set_parameter("epsilon", DataValue::Control(0.05));
    node.set_parameter("arg_count", DataValue::Control(2.0));
    node.set_parameter("arg2", DataValue::Control(1.0));

    let first_out = harness.process(&mut node, vec![DataValue::Control(0.50)], FRAMES);
    assert_eq!(first_out.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    let first_ev = cons.pop().expect("First block should always emit");
    assert!((first_ev.values[0] - 0.50).abs() < OSC_TOLERANCE);

    // Sub-epsilon change (0.50 -> 0.52, delta = 0.02 < 0.05) is suppressed.
    let sub_out = harness.process(&mut node, vec![DataValue::Control(0.52)], FRAMES);
    assert_eq!(sub_out.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    assert_eq!(cons.slots(), 0);

    // Above-epsilon change on arg2 (1.0 -> 1.1, delta = 0.10 >= 0.05) triggers emission.
    node.set_parameter("arg2", DataValue::Control(1.10));
    let trig_out = harness.process(&mut node, vec![DataValue::Control(0.52)], FRAMES);
    assert_eq!(trig_out.len(), 1);
    assert_eq!(node.emitted_packets(), 2);
    let second_ev = cons.pop().expect("Above-epsilon arg2 change must emit");
    assert!((second_ev.values[1] - 1.10).abs() < OSC_TOLERANCE);

    // Reset clears hysteresis history and packet counter.
    node.reset();
    assert_eq!(node.emitted_packets(), 0);
    let reset_out = harness.process(&mut node, vec![DataValue::Control(0.52)], FRAMES);
    assert_eq!(reset_out.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    assert_eq!(cons.slots(), 1);
}

#[test]
fn test_osc_out_decimation_cadence_and_bypass() {
    let (prod, mut cons) = RingBuffer::<ExternalSignalEvent>::new(RING_CAPACITY);
    let mut harness = TestHarness::new()
        .with_sample_rate(TEST_SAMPLE_RATE)
        .with_channels(2);
    let mut node = OscOutNode::default();
    node.set_producer(Some(prod));
    // At 10,000 Hz sample rate and 10 Hz OSC rate, 1 packet is emitted every 1,000 samples.
    node.set_parameter("rate", DataValue::Control(10.0));
    node.set_parameter("epsilon", DataValue::Control(0.0));

    node.set_bypass(true);
    assert!(node.is_bypassed());
    node.set_bypass(false);
    assert!(!node.is_bypassed());

    // 4 blocks of 200 frames = 800 samples (< 1,000 threshold -> 0 packets).
    for i in 0..4 {
        let out = harness.process(&mut node, vec![DataValue::Control(i as f32)], 200);
        assert_eq!(out.len(), 1);
    }
    assert_eq!(node.emitted_packets(), 0);
    assert_eq!(cons.slots(), 0);

    // 5th block reaches 1,000 samples -> emits exactly 1 packet.
    let fifth_out = harness.process(&mut node, vec![DataValue::Control(0.9)], 200);
    assert_eq!(fifth_out.len(), 1);
    assert_eq!(node.emitted_packets(), 1);
    let ev = cons
        .pop()
        .expect("Expected packet at 1,000-sample boundary");
    assert_eq!(ev.sample_frame, 1_000);
    assert!((ev.values[0] - 0.9).abs() < OSC_TOLERANCE);
}
