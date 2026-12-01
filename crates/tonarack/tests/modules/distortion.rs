use audio_engine::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::distortion::DistortionNode,
};
use tonarack::{core::module::TonaRackModule, modules::distortion::DistortionModule};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

const SAMPLE_RATE_HZ: f64 = 44_100.0;
const STEREO_CHANNELS: usize = 2;
const TEST_FRAMES: usize = 64;
const DEFAULT_DRIVE: f32 = 0.5;
const DEFAULT_MIX: f32 = 1.0;
const DEFAULT_GAIN: f32 = 1.0;
const UPDATED_DRIVE: f32 = 0.8;
const UPDATED_MIX: f32 = 0.5;
const UPDATED_GAIN: f32 = 1.5;
const INPUT_LEVEL: f32 = 0.5;
const MODE_TANH: f32 = 0.0;
const MODE_OVERDRIVE: f32 = 1.0;
const MODE_WAVEFOLDER: f32 = 2.0;
const MODE_BITCRUSHER: f32 = 3.0;
const OVERDRIVE_DRIVE: f32 = 4.0;
const WAVEFOLDER_FOLDS: f32 = 2.0;
const BITCRUSHER_BITS: f32 = 8.0;
const BITCRUSHER_DOWNSAMPLE: f32 = 1.0;
const NEUTRAL_TONE: f32 = 0.5;
const ZERO_SYMMETRY: f32 = 0.0;
const OVERSAMPLE_OFF: f32 = 0.0;
const OVERDRIVE_CEILING: f32 = 1.1;
const WAVEFOLDER_CEILING: f32 = 1.01;

#[test]
fn test_distortion_module_metadata() {
    let module = DistortionModule;
    assert_eq!(module.name(), "Distortion");
    assert_eq!(module.category(), "Effect");
    assert_ne!(module.documentation(), "");
    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "Distortion");
    let state = module.default_state();
    assert_eq!(state.typetag_name(), "Distortion");
}

#[test]
fn test_distortion_parameters() {
    let mut node = DistortionNode::default();

    // Default values
    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, DEFAULT_DRIVE);
    } else {
        panic!("Expected drive parameter");
    }
    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, DEFAULT_MIX);
    } else {
        panic!("Expected mix parameter");
    }
    if let Some(DataValue::Control(v)) = node.get_parameter("gain") {
        assert_eq!(v, DEFAULT_GAIN);
    } else {
        panic!("Expected gain parameter");
    }

    // Set valid parameters
    node.set_parameter("drive", DataValue::Control(UPDATED_DRIVE));
    if let Some(DataValue::Control(v)) = node.get_parameter("drive") {
        assert_eq!(v, UPDATED_DRIVE);
    } else {
        panic!("Expected updated drive parameter");
    }

    node.set_parameter("mix", DataValue::Control(UPDATED_MIX));
    if let Some(DataValue::Control(v)) = node.get_parameter("mix") {
        assert_eq!(v, UPDATED_MIX);
    } else {
        panic!("Expected updated mix parameter");
    }

    node.set_parameter("gain", DataValue::Control(UPDATED_GAIN));
    if let Some(DataValue::Control(v)) = node.get_parameter("gain") {
        assert_eq!(v, UPDATED_GAIN);
    } else {
        panic!("Expected updated gain parameter");
    }
}

#[test]
fn test_distortion_process() {
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(SAMPLE_RATE_HZ as f32, STEREO_CHANNELS, 0);
    context.transport = &transport;

    let mut node = DistortionNode::default();

    let mut audio_in = pool.get_audio_buffer(TEST_FRAMES, STEREO_CHANNELS);
    let raw = audio_in.as_raw_mut();
    for (i, sample) in raw
        .iter_mut()
        .enumerate()
        .take(TEST_FRAMES * STEREO_CHANNELS)
    {
        *sample = if i % 2 == 0 {
            INPUT_LEVEL
        } else {
            -INPUT_LEVEL
        };
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(MODE_TANH),
        DataValue::Control(DEFAULT_DRIVE),
        DataValue::Control(DEFAULT_MIX),
        DataValue::Control(DEFAULT_GAIN),
        DataValue::Control(OVERSAMPLE_OFF),
    ];

    let mut outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();

    let out_batch = outputs.remove(0);
    if let DataValue::Audio(out_audio) = out_batch {
        assert_eq!(out_audio.frames(), TEST_FRAMES);
        assert_eq!(out_audio.channels(), STEREO_CHANNELS);

        let raw_out = out_audio.as_raw();
        for &sample in raw_out.iter().take(TEST_FRAMES * STEREO_CHANNELS) {
            assert!(sample.abs() <= DEFAULT_GAIN);
            assert!(sample != 0.0);
        }
    } else {
        panic!("Expected Audio output");
    }
}

#[test]
fn test_distortion_overdrive_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DistortionNode::default();

    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(MODE_OVERDRIVE),
        create_control_input(OVERDRIVE_DRIVE),
        create_control_input(DEFAULT_MIX),
        create_control_input(DEFAULT_GAIN),
        create_control_input(OVERSAMPLE_OFF),
        create_control_input(NEUTRAL_TONE),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);
    assert_eq!(out_buf.len(), TEST_FRAMES * STEREO_CHANNELS);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Overdrive mode should produce non-silent output"
    );

    for &sample in &out_buf {
        assert!(
            sample.abs() <= OVERDRIVE_CEILING,
            "Overdrive mode output should be bounded, got {sample}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_distortion_wavefolder_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DistortionNode::default();

    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(MODE_WAVEFOLDER),
        create_control_input(WAVEFOLDER_FOLDS),
        create_control_input(DEFAULT_MIX),
        create_control_input(DEFAULT_GAIN),
        create_control_input(OVERSAMPLE_OFF),
        create_control_input(NEUTRAL_TONE),
        create_control_input(ZERO_SYMMETRY),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);
    assert_eq!(out_buf.len(), TEST_FRAMES * STEREO_CHANNELS);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Wavefolder mode should produce non-silent output"
    );

    for &sample in &out_buf {
        assert!(
            sample.abs() <= WAVEFOLDER_CEILING,
            "Wavefolder mode output should be bounded, got {sample}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_distortion_bitcrusher_processing() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = DistortionNode::default();

    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(MODE_BITCRUSHER),
        create_control_input(DEFAULT_GAIN),
        create_control_input(DEFAULT_MIX),
        create_control_input(DEFAULT_GAIN),
        create_control_input(OVERSAMPLE_OFF),
        create_control_input(NEUTRAL_TONE),
        create_control_input(ZERO_SYMMETRY),
        create_control_input(BITCRUSHER_BITS),
        create_control_input(BITCRUSHER_DOWNSAMPLE),
    ];
    let batch = DataBatch::new(inputs);
    let outputs = node
        .process_buffer(batch, TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);
    assert_eq!(out_buf.len(), TEST_FRAMES * STEREO_CHANNELS);

    let has_nonzero = out_buf.iter().any(|&s| s != 0.0);
    assert!(
        has_nonzero,
        "Bitcrusher mode should produce non-silent output"
    );

    node.reset();
    node.deactivate();
}
