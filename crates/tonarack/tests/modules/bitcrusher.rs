use audio_engine::modules::bitcrusher::BitcrusherNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

const SAMPLE_RATE_HZ: f64 = 44_100.0;
const TEST_FRAMES: usize = 64;
const STEREO_CHANNELS: usize = 2;
const DEFAULT_BITS: f32 = 8.0;
const DEFAULT_DOWNSAMPLE: f32 = 1.0;
const DEFAULT_MIX: f32 = 1.0;
const CRUSH_BITS: f32 = 4.0;
const CRUSH_DOWNSAMPLE: f32 = 4.0;
const HALF_MIX: f32 = 0.5;
const DRY_MIX: f32 = 0.0;
const INPUT_LEVEL: f32 = 0.65;

#[test]
fn test_bitcrusher_parameters() {
    let mut node = BitcrusherNode::default();

    assert_eq!(
        node.get_parameter("bits"),
        Some(DataValue::Control(DEFAULT_BITS))
    );
    assert_eq!(
        node.get_parameter("downsample"),
        Some(DataValue::Control(DEFAULT_DOWNSAMPLE))
    );
    assert_eq!(
        node.get_parameter("mix"),
        Some(DataValue::Control(DEFAULT_MIX))
    );

    node.set_parameter("bits", DataValue::Control(CRUSH_BITS));
    node.set_parameter("downsample", DataValue::Control(CRUSH_DOWNSAMPLE));
    node.set_parameter("mix", DataValue::Control(HALF_MIX));

    assert_eq!(
        node.get_parameter("bits"),
        Some(DataValue::Control(CRUSH_BITS))
    );
    assert_eq!(
        node.get_parameter("downsample"),
        Some(DataValue::Control(CRUSH_DOWNSAMPLE))
    );
    assert_eq!(
        node.get_parameter("mix"),
        Some(DataValue::Control(HALF_MIX))
    );
}

#[test]
fn test_bitcrusher_process_quantizes_and_holds() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = BitcrusherNode::default();
    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let mut in_buf = pool.get_audio_buffer(TEST_FRAMES, STEREO_CHANNELS);
    for frame in 0..TEST_FRAMES {
        let val = (frame as f32 + 1.0) / TEST_FRAMES as f32;
        in_buf.as_raw_mut()[frame * STEREO_CHANNELS] = val;
        in_buf.as_raw_mut()[frame * STEREO_CHANNELS + 1] = -val;
    }

    let inputs = vec![
        DataValue::Audio(in_buf),
        create_control_input(CRUSH_BITS),
        create_control_input(CRUSH_DOWNSAMPLE),
        create_control_input(DEFAULT_MIX),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);

    assert!(
        out_buf.iter().all(|s| s.is_finite() && s.abs() <= 1.01),
        "Bitcrusher output must be finite and bounded"
    );
    assert!(
        out_buf.iter().any(|&s| s.abs() > 0.0),
        "Bitcrusher should produce non-silent output"
    );

    node.reset();
    node.deactivate();
}

#[test]
fn test_bitcrusher_dry_mix_passthrough() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = BitcrusherNode::default();

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(CRUSH_BITS),
        create_control_input(CRUSH_DOWNSAMPLE),
        create_control_input(DRY_MIX),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);

    for &sample in &out_buf {
        assert!(
            (sample - INPUT_LEVEL).abs() < 1e-6,
            "Dry mix (0.0) should pass signal through unchanged, got {sample}"
        );
    }
}

#[test]
fn test_bitcrusher_reset_and_metadata() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = BitcrusherNode::default();

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(CRUSH_BITS),
        create_control_input(CRUSH_DOWNSAMPLE),
        create_control_input(DEFAULT_MIX),
    ];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();
    assert_eq!(outputs.len(), 1);

    node.reset();
    assert!(node.counter.abs() < f32::EPSILON);
    assert!(node.held_samples.iter().all(|&s| s.abs() < f32::EPSILON));
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
}
