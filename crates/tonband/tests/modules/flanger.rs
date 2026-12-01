use tonband::{
    graph::{DataValue, GraphNode},
    modules::flanger::FlangerNode,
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

#[test]
fn test_flanger_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FlangerNode::default();
    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_flanger_modifies_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = FlangerNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("feedback", DataValue::Control(0.8));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff > 0.0001,
        "Flanger should modify signal, avg diff={diff}"
    );
}

#[test]
fn test_flanger_feedback_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_feedback = |harness: &mut TestHarness, fb: f32| -> Vec<f32> {
        let mut node = FlangerNode::default();
        node.set_parameter("feedback", DataValue::Control(fb));
        node.set_parameter("mix", DataValue::Control(1.0));
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_lo = process_with_feedback(&mut harness, 0.0);
    let out_hi = process_with_feedback(&mut harness, 0.9);

    let diff: f32 = out_lo
        .iter()
        .zip(out_hi.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_lo.len() as f32;
    assert!(
        diff > 0.0001,
        "Different feedback should produce different output, avg diff={diff}"
    );
}

// ── Edge case tests ──────────────────────────────────────────────────

#[test]
fn test_flanger_zero_depth() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = FlangerNode::default();
    node.set_parameter("depth", DataValue::Control(0.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Zero depth means constant short delay — output should still be non-silent
    assert!(
        !out_data.iter().all(|&s| s.abs() < 1e-6),
        "Zero depth should still produce output"
    );
    // All values must be finite
    for &s in &out_data {
        assert!(
            s.is_finite(),
            "Output must be finite at zero depth, got {s}"
        );
    }
}

#[test]
fn test_flanger_max_feedback_bounded() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = FlangerNode::default();
    node.set_parameter("feedback", DataValue::Control(0.99));
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("depth", DataValue::Control(1.0));
    node.set_parameter("rate", DataValue::Control(2.0));

    // Process multiple blocks to let feedback accumulate
    for block in 0..5 {
        let signal = make_stereo_sine(FRAMES);
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(
                s.is_finite(),
                "Output must remain finite with high feedback at block {block}, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Output must stay bounded with max feedback at block {block}, got {s}"
            );
        }
    }
}

#[test]
fn test_flanger_silent_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = FlangerNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));
    node.set_parameter("feedback", DataValue::Control(0.5));

    let silent = vec![0.0f32; FRAMES * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silent output, got max={max_abs}"
    );
}

#[test]
fn test_flanger_sweep_range() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    // Test extreme rate values
    for rate in [0.1, 1.0, 5.0, 10.0] {
        let mut node = FlangerNode::default();
        node.set_parameter("rate", DataValue::Control(rate));
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("depth", DataValue::Control(1.0));
        let audio_in = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(
                s.is_finite(),
                "Output must be finite at rate={rate}, got {s}"
            );
        }
        assert!(
            !out_data.iter().all(|&s| s.abs() < 1e-6),
            "Flanger at rate={rate} should produce output"
        );
    }
}

#[test]
fn test_flanger_stereo_independence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = FlangerNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("depth", DataValue::Control(0.7));

    // Warm up so smoothers converge from defaults to target values
    for _ in 0..50 {
        let warmup_buf = harness.create_audio(&vec![0.0f32; 64 * 2], 2);
        harness.process(&mut node, vec![warmup_buf], 64);
    }

    // Left channel = sine, Right channel = 0
    let mut asymmetric = vec![0.0f32; FRAMES * 2];
    for i in 0..FRAMES {
        asymmetric[i * 2] =
            (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin() * 0.5;
    }

    let audio_in = harness.create_audio(&asymmetric, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Left should have signal, right should be near-silent
    let left_rms: f32 = out_data.iter().step_by(2).map(|x| x * x).sum::<f32>() / (FRAMES as f32);
    let right_rms: f32 = out_data
        .iter()
        .skip(1)
        .step_by(2)
        .map(|x| x * x)
        .sum::<f32>()
        / (FRAMES as f32);

    assert!(left_rms.sqrt() > 0.01, "Left channel should have signal");
    assert!(
        right_rms.sqrt() < left_rms.sqrt(),
        "Right channel should have less energy: L_rms={}, R_rms={}",
        left_rms.sqrt(),
        right_rms.sqrt()
    );
}
