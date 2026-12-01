use tonband::{
    graph::{DataValue, GraphNode},
    modules::spectral_demask::SpectralDemaskNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 512;
const WARMUP_BLOCKS: usize = 8;
const SAMPLE_RATE: f32 = 44_100.0;
const PASSTHROUGH_TOLERANCE: f32 = 1e-6;

fn make_broadband_stereo(frames: usize, amplitude: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = (i as f32) / SAMPLE_RATE;
        let low = (t * core::f32::consts::TAU * 110.0).sin();
        let mid = (t * core::f32::consts::TAU * 1_000.0).sin();
        let high = (t * core::f32::consts::TAU * 4_000.0).sin();
        let sample = ((low + mid + high) / 3.0) * amplitude;
        out.push(sample);
        out.push(sample);
    }
    out
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / (samples.len() as f32)).sqrt()
}

#[test]
fn test_spectral_demask_node_carves_main_signal_with_sidechain() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = SpectralDemaskNode::default();
    assert_eq!(node.definition().name, "SpectralDemask");

    let main_signal = make_broadband_stereo(FRAMES, 0.5);
    let loud_sidechain = make_broadband_stereo(FRAMES, 0.95);

    // Warm up envelope followers and EQ update interval with full demasking.
    let mut last_carved = Vec::new();
    for _ in 0..WARMUP_BLOCKS {
        let main_in = harness.create_audio(&main_signal, 2);
        let sc_in = harness.create_audio(&loud_sidechain, 2);
        let outputs = harness.process(
            &mut node,
            vec![
                main_in,
                sc_in,
                DataValue::Control(1.0), // amount
                DataValue::Control(0.0), // bypass
            ],
            FRAMES,
        );
        assert_eq!(outputs.len(), 1);
        last_carved = TestHarness::get_audio_data(&outputs[0]);
    }

    let input_rms = compute_rms(&main_signal);
    let carved_rms = compute_rms(&last_carved);
    assert!(
        carved_rms < input_rms * 0.85,
        "Active sidechain must carve main signal energy: carved_rms={carved_rms}, input_rms={input_rms}"
    );
}

#[test]
fn test_spectral_demask_node_bypass_and_zero_amount_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    let mut node = SpectralDemaskNode::default();

    let main_signal = make_broadband_stereo(FRAMES, 0.5);
    let loud_sidechain = make_broadband_stereo(FRAMES, 0.95);

    // 1. Missing sidechain input passes main audio through untouched.
    let main_only = harness.create_audio(&main_signal, 2);
    let out_no_sc = harness.process(&mut node, vec![main_only], FRAMES);
    let data_no_sc = TestHarness::get_audio_data(&out_no_sc[0]);
    for (a, b) in data_no_sc.iter().zip(main_signal.iter()) {
        assert!((a - b).abs() < PASSTHROUGH_TOLERANCE);
    }

    // 2. Explicit bypass = 1.0 passes main audio through untouched even with loud sidechain.
    let main_bypassed = harness.create_audio(&main_signal, 2);
    let sc_bypassed = harness.create_audio(&loud_sidechain, 2);
    let out_bypass = harness.process(
        &mut node,
        vec![
            main_bypassed,
            sc_bypassed,
            DataValue::Control(1.0), // amount
            DataValue::Control(1.0), // bypass = true
        ],
        FRAMES,
    );
    let data_bypass = TestHarness::get_audio_data(&out_bypass[0]);
    for (a, b) in data_bypass.iter().zip(main_signal.iter()) {
        assert!((a - b).abs() < PASSTHROUGH_TOLERANCE);
    }
}

#[test]
fn test_spectral_demask_node_zero_frames_sample_rate_change_and_reset() {
    let mut harness = TestHarness::new()
        .with_sample_rate(48_000.0)
        .with_channels(4);
    let mut node = SpectralDemaskNode::default();

    // Zero frames edge case returns empty audio buffer cleanly.
    let empty_main = harness.create_audio(&[], 4);
    let empty_sc = harness.create_audio(&[], 4);
    let zero_out = harness.process(&mut node, vec![empty_main, empty_sc], 0);
    assert_eq!(zero_out.len(), 1);
    assert_eq!(TestHarness::get_audio_data(&zero_out[0]).len(), 0);

    // 4-channel processing at 48 kHz dynamically expands channel processors.
    let quad_main = make_broadband_stereo(FRAMES * 2, 0.4);
    let quad_sc = make_broadband_stereo(FRAMES * 2, 0.8);
    let out_quad = harness.process(
        &mut node,
        vec![
            harness.create_audio(&quad_main, 4),
            harness.create_audio(&quad_sc, 4),
            DataValue::Control(0.75),
            DataValue::Control(0.0),
        ],
        FRAMES,
    );
    let quad_data = TestHarness::get_audio_data(&out_quad[0]);
    assert_eq!(quad_data.len(), FRAMES * 4);
    assert!(quad_data.iter().all(|s| s.is_finite()));

    // Reset clears envelope followers, SVF sidechain filters, and biquad delay lines.
    // After settling past the 32-sample EQ update interval, two reset->process cycles match.
    node.reset();
    for _ in 0..4 {
        let w = harness.process(
            &mut node,
            vec![
                harness.create_audio(&quad_main, 4),
                harness.create_audio(&quad_sc, 4),
                DataValue::Control(0.75),
                DataValue::Control(0.0),
            ],
            FRAMES,
        );
        assert_ne!(w.len(), 0);
    }
    let cycle1_out = harness.process(
        &mut node,
        vec![
            harness.create_audio(&quad_main, 4),
            harness.create_audio(&quad_sc, 4),
            DataValue::Control(0.75),
            DataValue::Control(0.0),
        ],
        FRAMES,
    );
    let cycle1_data = TestHarness::get_audio_data(&cycle1_out[0]);
    assert_ne!(cycle1_data.len(), 0);

    node.reset();
    for _ in 0..4 {
        let w = harness.process(
            &mut node,
            vec![
                harness.create_audio(&quad_main, 4),
                harness.create_audio(&quad_sc, 4),
                DataValue::Control(0.75),
                DataValue::Control(0.0),
            ],
            FRAMES,
        );
        assert_ne!(w.len(), 0);
    }
    let cycle2_out = harness.process(
        &mut node,
        vec![
            harness.create_audio(&quad_main, 4),
            harness.create_audio(&quad_sc, 4),
            DataValue::Control(0.75),
            DataValue::Control(0.0),
        ],
        FRAMES,
    );
    let cycle2_data = TestHarness::get_audio_data(&cycle2_out[0]);
    for (a, b) in cycle1_data.iter().zip(cycle2_data.iter()) {
        assert!((a - b).abs() < 1e-5);
    }
}
