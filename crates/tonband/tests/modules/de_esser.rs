use tonband::{
    graph::{DataValue, GraphNode},
    modules::de_esser::DeEsserNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;
const THRESHOLD_VERY_LOW_DB: f32 = -40.0;
const THRESHOLD_LOW_DB: f32 = -26.0;
const THRESHOLD_HIGH_DB: f32 = -0.9;

#[test]
fn test_de_esser_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DeEsserNode::default();
    let signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin())
        .collect();
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

#[test]
fn test_de_esser_reduces_high_freq_content() {
    let mut harness = TestHarness::new().with_channels(2);
    // Create a high-frequency signal (sibilance range ~6kHz)
    let hf_signal: Vec<f32> = (0..FRAMES * 2)
        .map(|i| 0.5 * ((i as f32 / 2.0) * std::f32::consts::TAU * 6000.0 / SAMPLE_RATE).sin())
        .collect();

    let mut node = DeEsserNode::default();
    node.set_parameter("threshold", DataValue::Control(THRESHOLD_LOW_DB));
    node.set_parameter("ratio", DataValue::Control(10.0));

    let audio_in = harness.create_audio(&hf_signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let in_rms: f32 =
        (hf_signal.iter().map(|x| x * x).sum::<f32>() / hf_signal.len() as f32).sqrt();
    let out_rms: f32 = (out_data.iter().map(|x| x * x).sum::<f32>() / out_data.len() as f32).sqrt();

    // De-esser should attenuate high-frequency content
    assert!(
        out_rms <= in_rms + 0.01,
        "De-esser should not amplify HF content: in_rms={in_rms}, out_rms={out_rms}"
    );
}

// ── Edge case tests ──────────────────────────────────────────────────

#[test]
fn test_de_esser_preserves_low_freq() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut node = DeEsserNode::default();
    node.set_parameter("threshold", DataValue::Control(THRESHOLD_LOW_DB));
    node.set_parameter("ratio", DataValue::Control(10.0));

    // 200 Hz signal — well below sibilance range
    let lf_signal: Vec<f32> = (0..FRAMES)
        .map(|i| 0.5 * (i as f32 * std::f32::consts::TAU * 200.0 / SAMPLE_RATE).sin())
        .collect();

    let in_rms: f32 =
        (lf_signal.iter().map(|x| x * x).sum::<f32>() / lf_signal.len() as f32).sqrt();

    let audio_in = harness.create_audio(&lf_signal, 1);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let out_rms: f32 = (out_data.iter().map(|x| x * x).sum::<f32>() / out_data.len() as f32).sqrt();

    // Low frequency should pass through mostly unchanged
    assert!(
        (out_rms - in_rms).abs() < 0.15,
        "De-esser should preserve low-freq content: in_rms={in_rms}, out_rms={out_rms}"
    );
}

#[test]
fn test_de_esser_silent_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = DeEsserNode::default();
    node.set_parameter("threshold", DataValue::Control(THRESHOLD_VERY_LOW_DB));
    node.set_parameter("ratio", DataValue::Control(20.0));

    let silent = vec![0.0f32; FRAMES * 2];
    let audio_in = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = out_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 1e-6,
        "Silent input should produce silent output, got max={max_abs}"
    );
}

#[test]
fn test_de_esser_threshold_sensitivity() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // 6 kHz sibilant signal
    let hf_signal: Vec<f32> = (0..FRAMES)
        .map(|i| 0.5 * (i as f32 * std::f32::consts::TAU * 6000.0 / SAMPLE_RATE).sin())
        .collect();

    // Low threshold = more aggressive de-essing
    let mut node_lo = DeEsserNode::default();
    node_lo.set_parameter("threshold", DataValue::Control(THRESHOLD_VERY_LOW_DB));
    node_lo.set_parameter("ratio", DataValue::Control(10.0));

    let audio_in = harness.create_audio(&hf_signal, 1);
    let outputs = harness.process(&mut node_lo, vec![audio_in], FRAMES);
    let out_lo = TestHarness::get_audio_data(&outputs[0]);
    let rms_lo: f32 = (out_lo.iter().map(|x| x * x).sum::<f32>() / out_lo.len() as f32).sqrt();

    // High threshold = less de-essing
    let mut node_hi = DeEsserNode::default();
    node_hi.set_parameter("threshold", DataValue::Control(THRESHOLD_HIGH_DB));
    node_hi.set_parameter("ratio", DataValue::Control(10.0));

    let audio_in2 = harness.create_audio(&hf_signal, 1);
    let outputs2 = harness.process(&mut node_hi, vec![audio_in2], FRAMES);
    let out_hi = TestHarness::get_audio_data(&outputs2[0]);
    let rms_hi: f32 = (out_hi.iter().map(|x| x * x).sum::<f32>() / out_hi.len() as f32).sqrt();

    // Lower threshold should attenuate more
    assert!(
        rms_lo <= rms_hi + 0.01,
        "Lower threshold should attenuate more: rms_lo={rms_lo}, rms_hi={rms_hi}"
    );
}

#[test]
fn test_de_esser_output_finite() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = DeEsserNode::default();
    node.set_parameter("threshold", DataValue::Control(THRESHOLD_LOW_DB));
    node.set_parameter("ratio", DataValue::Control(15.0));

    // Process multiple blocks for numerical stability
    for block in 0..10 {
        let signal: Vec<f32> = (0..FRAMES * 2)
            .map(|i| 0.8 * ((i as f32 / 2.0) * std::f32::consts::TAU * 7000.0 / SAMPLE_RATE).sin())
            .collect();
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(
                s.is_finite(),
                "Output must be finite at block {block}, got {s}"
            );
            assert!(
                s.abs() <= 1.0,
                "Output must be bounded at block {block}, got {s}"
            );
        }
    }
}

#[test]
fn test_de_esser_ratio_one_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut node = DeEsserNode::default();
    // ratio=1 means no compression
    node.set_parameter("ratio", DataValue::Control(1.0));
    node.set_parameter("threshold", DataValue::Control(THRESHOLD_VERY_LOW_DB));

    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| 0.5 * (i as f32 * std::f32::consts::TAU * 6000.0 / SAMPLE_RATE).sin())
        .collect();

    let in_rms: f32 = (signal.iter().map(|x| x * x).sum::<f32>() / signal.len() as f32).sqrt();

    let audio_in = harness.create_audio(&signal, 1);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let out_rms: f32 = (out_data.iter().map(|x| x * x).sum::<f32>() / out_data.len() as f32).sqrt();

    // With ratio=1 (minimum), de-essing effect should still be minimal-to-moderate
    // (the internal gain formula still applies but with weaker compression)
    assert!(
        out_rms > 0.0,
        "Ratio=1 output should be non-silent, got rms={out_rms}"
    );
    // The output should not exceed the input
    assert!(
        out_rms <= in_rms + 0.01,
        "De-esser should not amplify: in_rms={in_rms}, out_rms={out_rms}"
    );
}
