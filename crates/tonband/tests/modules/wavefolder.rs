use tonband::{
    graph::{DataValue, GraphNode},
    modules::wavefolder::WavefolderNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;
const TEST_FREQ: f32 = 440.0;

fn make_stereo_sine(frames: usize) -> Vec<f32> {
    (0..frames * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect()
}

/// Wavefolder should produce non-silent output when fed audio.
#[test]
fn test_wavefolder_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Wavefolding should keep output bounded within [-1, 1] regardless of folds.
#[test]
fn test_wavefolder_output_bounded() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();
    node.set_parameter("folds", DataValue::Control(8.0));
    node.set_parameter("symmetry", DataValue::Control(0.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs <= 1.01,
        "Wavefolder output should stay bounded, got max={max_abs}"
    );
}

/// More folds should create more harmonic content (higher distortion).
#[test]
fn test_wavefolder_more_folds_more_harmonics() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_and_measure = |harness: &mut TestHarness, folds: f32| -> f32 {
        let mut node = WavefolderNode::default();
        node.set_parameter("folds", DataValue::Control(folds));
        node.set_parameter("symmetry", DataValue::Control(0.0));
        node.set_parameter("mix", DataValue::Control(1.0));

        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        signal
            .iter()
            .zip(out_data.iter())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / signal.len() as f32
    };

    let diff_few_folds = process_and_measure(&mut harness, 1.0);
    let diff_many_folds = process_and_measure(&mut harness, 8.0);

    assert!(
        diff_many_folds > diff_few_folds,
        "More folds should produce more distortion: few={diff_few_folds}, many={diff_many_folds}"
    );
}

/// Symmetry parameter should create asymmetric folding, changing the output character.
#[test]
fn test_wavefolder_symmetry_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_symmetry = |harness: &mut TestHarness, symmetry: f32| -> Vec<f32> {
        let mut node = WavefolderNode::default();
        node.set_parameter("folds", DataValue::Control(4.0));
        node.set_parameter("symmetry", DataValue::Control(symmetry));
        node.set_parameter("mix", DataValue::Control(1.0));

        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_symmetric = process_with_symmetry(&mut harness, 0.0);
    let out_asymmetric = process_with_symmetry(&mut harness, 0.8);

    let diff: f32 = out_symmetric
        .iter()
        .zip(out_asymmetric.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_symmetric.len() as f32;
    assert!(
        diff > 0.001,
        "Different symmetry values should produce different outputs, avg diff={diff}"
    );
}

/// Folds=1 with zero symmetry should be near-transparent (fold(x*1) ≈ x for |x| < 1),
/// accounting for the reported 2x oversampler group delay (`latency_samples()`).
#[test]
fn test_wavefolder_single_fold_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();
    node.set_parameter("folds", DataValue::Control(1.0));
    node.set_parameter("symmetry", DataValue::Control(0.0));
    node.set_parameter("mix", DataValue::Control(1.0));
    let lat_samples = (tonband::graph::GraphNode::latency_samples(&node) as usize) * 2;

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let skip = 16usize;
    let max_diff: f32 = signal[skip..signal.len() - lat_samples]
        .iter()
        .zip(out_data[skip + lat_samples..].iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.12,
        "Single fold should be near-passthrough (latency-aligned, with DC-blocker phase), max diff={max_diff}"
    );
}

/// Mix=0 should produce dry passthrough aligned to `latency_samples()`.
#[test]
fn test_wavefolder_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();
    node.set_parameter("folds", DataValue::Control(8.0));
    node.set_parameter("mix", DataValue::Control(0.0));
    let lat_samples = (tonband::graph::GraphNode::latency_samples(&node) as usize) * 2;

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let skip = 16usize;
    let max_diff: f32 = signal[skip..signal.len() - lat_samples]
        .iter()
        .zip(out_data[skip + lat_samples..].iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.08,
        "Mix=0 should pass through unchanged (latency-aligned), max diff={max_diff}"
    );
}

/// Silent input should produce silent output.
#[test]
fn test_wavefolder_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();

    let silent = vec![0.0f32; FRAMES * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.001,
        "Silent input should produce silent output, got max={max_abs}"
    );
}

/// Zero frames should not panic.
#[test]
fn test_wavefolder_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavefolderNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}
