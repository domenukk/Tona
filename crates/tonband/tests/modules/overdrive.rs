use tonband::{
    graph::{DataValue, GraphNode},
    modules::overdrive::OverdriveNode,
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

/// Overdrive should produce non-silent output when fed audio.
#[test]
fn test_overdrive_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Soft-clip distortion should keep output bounded (x / (1 + |x|) is always < 1).
#[test]
fn test_overdrive_soft_clip_bounds_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();
    node.set_parameter("drive", DataValue::Control(20.0));
    node.set_parameter("tone", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs <= 1.01,
        "Soft-clip output should stay bounded, got max={max_abs}"
    );
}

/// Higher drive should produce more saturation (lower crest factor = more compressed).
#[test]
fn test_overdrive_drive_increases_saturation() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_and_crest = |harness: &mut TestHarness, drive: f32| -> f32 {
        let mut node = OverdriveNode::default();
        node.set_parameter("drive", DataValue::Control(drive));
        node.set_parameter("tone", DataValue::Control(1.0));
        node.set_parameter("mix", DataValue::Control(1.0));

        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        // Measure crest factor: peak / RMS. More saturation = lower crest factor.
        let peak = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        let rms = (out_data.iter().map(|s| s * s).sum::<f32>() / out_data.len() as f32).sqrt();
        if rms > 1e-10 { peak / rms } else { f32::MAX }
    };

    let crest_low_drive = process_and_crest(&mut harness, 1.0);
    let crest_high_drive = process_and_crest(&mut harness, 20.0);

    assert!(
        crest_high_drive < crest_low_drive,
        "Higher drive should produce lower crest factor (more compression): low_drive={crest_low_drive}, high_drive={crest_high_drive}"
    );
}

/// Tone parameter should act as a low-pass filter, changing the output character.
#[test]
fn test_overdrive_tone_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_tone = |harness: &mut TestHarness, tone: f32| -> Vec<f32> {
        let mut node = OverdriveNode::default();
        node.set_parameter("drive", DataValue::Control(10.0));
        node.set_parameter("tone", DataValue::Control(tone));
        node.set_parameter("mix", DataValue::Control(1.0));

        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_dark = process_with_tone(&mut harness, 0.1);
    let out_bright = process_with_tone(&mut harness, 1.0);

    let diff: f32 = out_dark
        .iter()
        .zip(out_bright.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_dark.len() as f32;
    assert!(
        diff > 0.001,
        "Different tone values should produce different outputs, avg diff={diff}"
    );
}

/// Mix=0 should produce dry passthrough.
#[test]
fn test_overdrive_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();
    node.set_parameter("drive", DataValue::Control(20.0));
    node.set_parameter("mix", DataValue::Control(0.0));

    // Warm up so smoothers converge from defaults to target values
    for _ in 0..50 {
        let warmup_buf = harness.create_audio(&vec![0.0f32; 64 * 2], 2);
        harness.process(&mut node, vec![warmup_buf], 64);
    }

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>();
    assert!(
        diff < 1.0,
        "Mix=0 should pass through unchanged, total diff={diff}"
    );
}

/// Drive=1 with tone=1 should barely modify a quiet signal.
#[test]
fn test_overdrive_minimal_drive_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();
    node.set_parameter("drive", DataValue::Control(1.0));
    node.set_parameter("tone", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    // Warm up so smoothers converge from defaults to target values
    // (drive default=5.0 needs to converge to 1.0, tone default=0.5 to 1.0)
    for _ in 0..50 {
        let warmup_buf = harness.create_audio(&vec![0.0f32; 64 * 2], 2);
        harness.process(&mut node, vec![warmup_buf], 64);
    }

    // Use a quiet signal so soft-clip is near-linear
    let quiet_signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin() * 0.1)
        .collect();

    let audio_in = harness.create_audio(&quiet_signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // x / (1 + |x|) ≈ x for small x, so output should be close to input
    let max_diff: f32 = quiet_signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.05,
        "Minimal drive on quiet signal should be near passthrough, max diff={max_diff}"
    );
}

/// Silent input should produce silent output.
#[test]
fn test_overdrive_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();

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
fn test_overdrive_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = OverdriveNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}
