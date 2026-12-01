//! Integration tests for the `LinearPhaseEqNode` module.

use std::f32::consts::PI;

use tonband::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::linear_phase_eq::LinearPhaseEqNode,
};

mod harness;
use harness::TestHarness;

const FIR_TAPS: usize = LinearPhaseEqNode::FIR_TAPS;
const FIR_CENTRE: usize = LinearPhaseEqNode::FIR_CENTRE;
const NEUTRAL: [f32; 10] = [100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];

fn run_eq(
    harness: &mut TestHarness,
    node: &mut LinearPhaseEqNode,
    audio: &[f32],
    ch: usize,
    frames: usize,
    params: [f32; 10],
) -> Vec<f32> {
    let mut inputs = vec![harness.create_audio(audio, ch)];
    for &p in &params {
        inputs.push(DataValue::Control(p));
    }
    let batch = DataBatch::new(inputs);
    let ctx = tonband::graph::ProcessContext {
        active_take: None,
        budget_start_time: None,
        precision: tonband::graph::context::ProcessingPrecision::F32,
        sample_rate: harness.sample_rate,
        transport: &harness.transport,
        delta_time: harness.delta_time,
        channels: harness.channels,
        node_id: tonband::graph::NodeId::default(),
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        budget_micros: u64::MAX,
        hardware_input: None,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
    };
    let out = node.process_buffer(batch, frames, &mut harness.pool, &ctx);
    TestHarness::get_audio_data(&out.into_inner()[0])
}

#[test]
fn test_neutral_eq_passthrough_with_latency() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let frames = FIR_TAPS + 512;
    let input: Vec<f32> = (0..frames)
        .map(|i| (i as f32 / frames as f32 * 2.0 * PI * 5.0).sin() * 0.5)
        .collect();
    let output = run_eq(&mut h, &mut node, &input, 1, frames, NEUTRAL);
    for i in FIR_CENTRE..frames {
        let expected = input[i - FIR_CENTRE];
        let got = output[i];
        assert!(
            (got - expected).abs() < 0.01,
            "Neutral EQ: sample {i}: expected={expected:.4}, got={got:.4}"
        );
    }
}

#[test]
fn test_kernel_symmetry_via_impulse_response() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let params = [
        200.0, 6.0, 1000.0, -3.0, 2.0, 4000.0, 3.0, 1.0, 8000.0, -6.0,
    ];
    let len = FIR_TAPS + 256;
    let mut impulse = vec![0.0f32; len];
    impulse[0] = 1.0;
    let output = run_eq(&mut h, &mut node, &impulse, 1, len, params);
    for i in 1..FIR_CENTRE {
        let left = output[FIR_CENTRE - i];
        let right = output[FIR_CENTRE + i];
        assert!(
            (left - right).abs() < 1e-5,
            "Kernel not symmetric: [{} ]={left}, [{}]={right}",
            FIR_CENTRE - i,
            FIR_CENTRE + i
        );
    }
}

#[test]
fn test_low_shelf_boost_increases_low_frequency_energy() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let frames = FIR_TAPS + 512;
    let input = vec![0.5f32; frames];
    let mut n1 = LinearPhaseEqNode::default();
    let e1: f32 = run_eq(&mut h, &mut n1, &input, 1, frames, NEUTRAL)
        .iter()
        .skip(FIR_CENTRE)
        .map(|s| s * s)
        .sum();
    let mut n2 = LinearPhaseEqNode::default();
    let boosted = [100.0, 12.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
    let e2: f32 = run_eq(&mut h, &mut n2, &input, 1, frames, boosted)
        .iter()
        .skip(FIR_CENTRE)
        .map(|s| s * s)
        .sum();
    assert!(
        e2 > e1,
        "Low shelf +12dB should boost: neutral={e1:.4}, boosted={e2:.4}"
    );
}

#[test]
fn test_high_shelf_cut_reduces_high_frequency_energy() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let frames = FIR_TAPS + 512;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 10000.0 * i as f32 / 44_100.0).sin() * 0.5)
        .collect();
    let mut n1 = LinearPhaseEqNode::default();
    let e1: f32 = run_eq(&mut h, &mut n1, &input, 1, frames, NEUTRAL)
        .iter()
        .skip(FIR_CENTRE)
        .map(|s| s * s)
        .sum();
    let mut n2 = LinearPhaseEqNode::default();
    let cut = [100.0, 0.0, 500.0, 0.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, -12.0];
    let e2: f32 = run_eq(&mut h, &mut n2, &input, 1, frames, cut)
        .iter()
        .skip(FIR_CENTRE)
        .map(|s| s * s)
        .sum();
    assert!(
        e2 < e1,
        "High shelf -12dB should cut: neutral={e1:.4}, cut={e2:.4}"
    );
}

#[test]
fn test_extreme_gains_produce_finite_output() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let frames = 512;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin())
        .collect();
    let params = [
        80.0, 24.0, 500.0, -24.0, 10.0, 3000.0, 24.0, 0.1, 15000.0, -24.0,
    ];
    let output = run_eq(&mut h, &mut node, &input, 1, frames, params);
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Sample {i} non-finite: {s}");
    }
}

#[test]
fn test_zero_frames_no_panic() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let out = run_eq(&mut h, &mut node, &[], 1, 0, NEUTRAL);
    assert_eq!(out.len(), 0);
}

#[test]
fn test_stereo_processing() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut node = LinearPhaseEqNode::default();
    let frames = 256;
    let total = frames * 2;
    let input: Vec<f32> = (0..total).map(|i| (i as f32 * 0.01).sin() * 0.3).collect();
    let params = [
        200.0, 6.0, 1000.0, -3.0, 2.0, 4000.0, 0.0, 1.0, 8000.0, -6.0,
    ];
    let output = run_eq(&mut h, &mut node, &input, 2, frames, params);
    assert_eq!(output.len(), total);
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Stereo sample {i} non-finite: {s}");
    }
}

#[test]
fn test_silence_produces_silence() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let frames = 512;
    let output = run_eq(&mut h, &mut node, &vec![0.0; frames], 1, frames, NEUTRAL);
    let max = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max < 1e-6, "Silence in → silence out, max={max}");
}

#[test]
fn test_reset_clears_history() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = LinearPhaseEqNode::default();
    let input: Vec<f32> = (0..256).map(|i| (i as f32 * 0.01).sin()).collect();
    let out_primed = run_eq(&mut h, &mut node, &input, 1, 256, NEUTRAL);
    assert_eq!(out_primed.len(), 256);
    node.reset_impl();
    // After reset, processing an impulse should yield a clean kernel response
    let len = FIR_TAPS + 256;
    let mut impulse = vec![0.0f32; len];
    impulse[0] = 1.0;
    let out = run_eq(&mut h, &mut node, &impulse, 1, len, NEUTRAL);
    // Neutral kernel: impulse response should peak at FIR_CENTRE
    assert!(
        (out[FIR_CENTRE] - 1.0).abs() < 0.01,
        "After reset, impulse response peak should be ~1.0 at FIR_CENTRE, got {}",
        out[FIR_CENTRE]
    );
}

#[test]
fn test_peak_boost_at_target_frequency() {
    let mut h = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let frames = FIR_TAPS + 1024;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 500.0 * i as f32 / 44_100.0).sin() * 0.3)
        .collect();
    let mut n1 = LinearPhaseEqNode::default();
    let rms1: f32 = run_eq(&mut h, &mut n1, &input, 1, frames, NEUTRAL)[FIR_CENTRE..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    let mut n2 = LinearPhaseEqNode::default();
    let peak = [100.0, 0.0, 500.0, 12.0, 1.0, 2000.0, 0.0, 1.0, 5000.0, 0.0];
    let rms2: f32 = run_eq(&mut h, &mut n2, &input, 1, frames, peak)[FIR_CENTRE..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    assert!(
        rms2 > rms1 * 1.5,
        "Peak +12dB should boost: neutral={rms1:.4}, boosted={rms2:.4}"
    );
}
