use audio_engine::modules::wavefolder::WavefolderNode;
use tonarack::audio::graph::{DataBatch, DataValue, GraphNode};

use crate::common::{
    TestContextBuilder, create_audio_input, create_control_input, expect_audio_output,
};

const SAMPLE_RATE_HZ: f64 = 44_100.0;
const TEST_FRAMES: usize = 64;
const STEREO_CHANNELS: usize = 2;
const DEFAULT_FOLDS: f32 = 2.0;
const DEFAULT_SYMMETRY: f32 = 0.0;
const DEFAULT_MIX: f32 = 1.0;
const OVERSAMPLE_OFF: f32 = 0.0;
const OVERSAMPLE_ON: f32 = 1.0;
const UPDATED_FOLDS: f32 = 4.0;
const UPDATED_SYMMETRY: f32 = 0.25;
const UPDATED_MIX: f32 = 0.75;
const INPUT_LEVEL: f32 = 0.6;
const OUTPUT_CEILING: f32 = 1.05;

#[test]
fn test_wavefolder_parameters() {
    let mut node = WavefolderNode::default();

    assert_eq!(
        node.get_parameter("folds"),
        Some(DataValue::Control(DEFAULT_FOLDS))
    );
    assert_eq!(
        node.get_parameter("symmetry"),
        Some(DataValue::Control(DEFAULT_SYMMETRY))
    );
    assert_eq!(
        node.get_parameter("mix"),
        Some(DataValue::Control(DEFAULT_MIX))
    );
    assert_eq!(
        node.get_parameter("oversample"),
        Some(DataValue::Control(OVERSAMPLE_ON))
    );

    node.set_parameter("folds", DataValue::Control(UPDATED_FOLDS));
    node.set_parameter("symmetry", DataValue::Control(UPDATED_SYMMETRY));
    node.set_parameter("mix", DataValue::Control(UPDATED_MIX));
    node.set_parameter("oversample", DataValue::Control(OVERSAMPLE_OFF));

    assert_eq!(
        node.get_parameter("folds"),
        Some(DataValue::Control(UPDATED_FOLDS))
    );
    assert_eq!(
        node.get_parameter("symmetry"),
        Some(DataValue::Control(UPDATED_SYMMETRY))
    );
    assert_eq!(
        node.get_parameter("mix"),
        Some(DataValue::Control(UPDATED_MIX))
    );
    assert_eq!(
        node.get_parameter("oversample"),
        Some(DataValue::Control(OVERSAMPLE_OFF))
    );
}

#[test]
fn test_wavefolder_process_folds_signal() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = WavefolderNode::default();
    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(UPDATED_FOLDS),
        create_control_input(UPDATED_SYMMETRY),
        create_control_input(DEFAULT_MIX),
        create_control_input(OVERSAMPLE_OFF),
    ];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);

    assert!(
        out_buf.iter().any(|&s| s.abs() > 0.0),
        "Wavefolder should produce non-silent output"
    );
    for &sample in &out_buf {
        assert!(
            sample.is_finite() && sample.abs() <= OUTPUT_CEILING,
            "Wavefolder output should stay bounded, got {sample}"
        );
    }

    node.reset();
    node.deactivate();
}

#[test]
fn test_wavefolder_oversampled_process_and_reset() {
    let (mut pool, context) = TestContextBuilder::default().build();
    let mut node = WavefolderNode::default();
    node.activate(SAMPLE_RATE_HZ, TEST_FRAMES);

    let inputs = vec![
        create_audio_input(TEST_FRAMES, STEREO_CHANNELS, INPUT_LEVEL),
        create_control_input(UPDATED_FOLDS),
        create_control_input(UPDATED_SYMMETRY),
        create_control_input(DEFAULT_MIX),
        create_control_input(OVERSAMPLE_ON),
    ];
    let outputs = node
        .process_buffer(DataBatch::new(inputs), TEST_FRAMES, &mut pool, &context)
        .into_inner();
    let out_buf = expect_audio_output(&outputs, 0, TEST_FRAMES, STEREO_CHANNELS);

    assert!(
        out_buf.iter().any(|&s| s.abs() > 0.0),
        "Oversampled wavefolder should produce non-silent output"
    );
    for &sample in &out_buf {
        assert!(
            sample.is_finite() && sample.abs() <= OUTPUT_CEILING,
            "Oversampled wavefolder output should stay bounded, got {sample}"
        );
    }

    node.reset();
    assert!(node.dc_state.iter().all(|&s| s.abs() < f32::EPSILON));
    assert!(node.dc_prev_in.iter().all(|&s| s.abs() < f32::EPSILON));
    assert_eq!(node.latency_samples(), 2);
    node.set_parameter("oversample", DataValue::Control(OVERSAMPLE_OFF));
    assert_eq!(node.latency_samples(), 0);
    assert_eq!(node.active_voices(), 0);
    assert!(node.poll_status().is_none());
    node.deactivate();
}
