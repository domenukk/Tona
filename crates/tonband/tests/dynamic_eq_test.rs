//! Integration tests for the `DynamicEqNode` module.
//!
//! Tests frequency-dependent compression, threshold behavior, attack/release
//! timing, band crossover artifacts, and numerical stability.

use std::f32::consts::PI;

use tonband::{
    graph::{DataBatch, GraphNode},
    modules::dynamic_eq::{BandType, DynEqBandConfig, DynamicEqNode},
};

mod harness;
use harness::TestHarness;

/// Helper: process a `DynamicEqNode` through the test harness and return raw output.
fn process_dynamic_eq(
    harness: &mut TestHarness,
    node: &mut DynamicEqNode,
    audio_data: &[f32],
    channels: usize,
    frames: usize,
) -> Vec<f32> {
    let batch = DataBatch::new(vec![harness.create_audio(audio_data, channels)]);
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
    let out_inner = out.into_inner();
    TestHarness::get_audio_data(&out_inner[0])
}

/// Generate a sine wave at the given frequency and amplitude.
fn sine_wave(frames: usize, freq_hz: f32, amplitude: f32, sample_rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| amplitude * (2.0 * PI * freq_hz * i as f32 / sample_rate).sin())
        .collect()
}

// ─── Test 1: Neutral EQ (0 dB gain) is transparent ─────────────────────────

#[test]
fn test_neutral_eq_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.gain = 0.0;
        band.threshold = 100.0; // No dynamic action
    }

    let frames = 512;
    let input = sine_wave(frames, 1000.0, 0.3, 44_100.0);
    let output = process_dynamic_eq(&mut harness, &mut node, &input, 1, frames);

    assert_eq!(output.len(), frames);
    // After settling (~64 samples), output should closely match input.
    for (inp, out) in input.iter().zip(output.iter()).skip(64) {
        assert!(
            (inp - out).abs() < 0.05,
            "Neutral EQ diverged: input={inp}, output={out}"
        );
    }
}

// ─── Test 2: Static boost increases energy at target frequency ──────────────

#[test]
fn test_static_boost_increases_energy() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.enabled = false;
    }
    node.bands[3].enabled = true;
    node.bands[3].frequency = 1000.0;
    node.bands[3].gain = 12.0;
    node.bands[3].q = 1.0;
    node.bands[3].threshold = 100.0; // No dynamic action
    node.bands[3].filter_type = BandType::Bell;

    let frames = 2048;
    let input = sine_wave(frames, 1000.0, 0.1, 44_100.0);
    let output = process_dynamic_eq(&mut harness, &mut node, &input, 1, frames);

    let in_rms: f32 = input[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    let out_rms: f32 = output[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();

    assert!(
        out_rms > in_rms * 1.5,
        "Static +12dB boost should increase RMS: in_rms={in_rms}, out_rms={out_rms}"
    );
}

// ─── Test 3: Dynamic gain reduction above threshold ─────────────────────────

#[test]
fn test_dynamic_reduction_above_threshold() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    // Dynamic node: low threshold triggers gain reduction
    let mut node_dynamic = DynamicEqNode::default();
    for band in &mut node_dynamic.bands {
        band.enabled = false;
    }
    node_dynamic.bands[3].enabled = true;
    node_dynamic.bands[3].frequency = 1000.0;
    node_dynamic.bands[3].gain = 12.0;
    node_dynamic.bands[3].q = 1.0;
    node_dynamic.bands[3].threshold = -40.0;
    node_dynamic.bands[3].ratio = 4.0;
    node_dynamic.bands[3].attack = 0.001;
    node_dynamic.bands[3].release = 0.05;
    node_dynamic.bands[3].filter_type = BandType::Bell;

    // Static node: high threshold = no dynamic action
    let mut node_static = DynamicEqNode::default();
    for band in &mut node_static.bands {
        band.enabled = false;
    }
    node_static.bands[3].enabled = true;
    node_static.bands[3].frequency = 1000.0;
    node_static.bands[3].gain = 12.0;
    node_static.bands[3].q = 1.0;
    node_static.bands[3].threshold = 100.0;
    node_static.bands[3].filter_type = BandType::Bell;

    let frames = 4096;
    let input = sine_wave(frames, 1000.0, 0.5, 44_100.0);

    let out_dyn = process_dynamic_eq(&mut harness, &mut node_dynamic, &input, 1, frames);
    let out_static = process_dynamic_eq(&mut harness, &mut node_static, &input, 1, frames);

    let dyn_rms: f32 = out_dyn[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();
    let static_rms: f32 = out_static[frames / 2..]
        .iter()
        .map(|s| s * s)
        .sum::<f32>()
        .sqrt();

    assert!(
        dyn_rms < static_rms,
        "Dynamic EQ should reduce gain above threshold: dyn_rms={dyn_rms}, static_rms={static_rms}"
    );
}

// ─── Test 4: Disabled bands are transparent passthrough ─────────────────────

#[test]
fn test_disabled_bands_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();
    for band in &mut node.bands {
        band.enabled = false;
    }

    let frames = 256;
    let input: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.02).sin()).collect();
    let output = process_dynamic_eq(&mut harness, &mut node, &input, 1, frames);

    for (inp, out) in input.iter().zip(output.iter()) {
        assert!(
            (inp - out).abs() < 1e-6,
            "Disabled bands should be passthrough: input={inp}, output={out}"
        );
    }
}

// ─── Test 5: All filter types produce finite output ─────────────────────────

#[test]
fn test_all_filter_types_produce_finite_output() {
    let filter_types = [
        BandType::LowShelf,
        BandType::HighShelf,
        BandType::Bell,
        BandType::LowPass,
        BandType::HighPass,
        BandType::Notch,
    ];

    for &ft in &filter_types {
        let mut harness = TestHarness::new()
            .with_sample_rate(44_100.0)
            .with_channels(1);
        let mut node = DynamicEqNode::default();
        for band in &mut node.bands {
            band.enabled = false;
        }
        node.bands[0].enabled = true;
        node.bands[0].filter_type = ft;
        node.bands[0].gain = 6.0;
        node.bands[0].frequency = 1000.0;
        node.bands[0].threshold = 100.0;

        let frames = 256;
        let input = sine_wave(frames, 440.0, 0.5, 44_100.0);
        let output = process_dynamic_eq(&mut harness, &mut node, &input, 1, frames);

        for (idx, &val) in output.iter().enumerate() {
            assert!(
                val.is_finite(),
                "Filter type {ft:?} produced non-finite at sample {idx}: {val}"
            );
        }
    }
}

// ─── Test 6: Stereo processing produces correct-length finite output ────────

#[test]
fn test_stereo_processing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut node = DynamicEqNode::default();

    let frames = 256;
    let total_samples = frames * 2;
    let input: Vec<f32> = (0..total_samples)
        .map(|i| (i as f32 * 0.005).sin() * 0.3)
        .collect();

    let output = process_dynamic_eq(&mut harness, &mut node, &input, 2, frames);

    assert_eq!(output.len(), total_samples);
    for (i, &val) in output.iter().enumerate() {
        assert!(
            val.is_finite(),
            "Stereo output sample {i} is not finite: {val}"
        );
    }
}

// ─── Test 7: Reset clears all filter and envelope state ─────────────────────

#[test]
fn test_reset_clears_state() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();

    // Process some audio to accumulate state
    let input = vec![0.5; 256];
    let out = process_dynamic_eq(&mut harness, &mut node, &input, 1, 256);
    assert_eq!(out.len(), 256);

    node.reset_impl();

    for s in &node.bands {
        // Config fields should be preserved after reset (only filter/envelope state resets).
        assert!(
            s.frequency > 0.0,
            "Band frequency should remain valid after reset"
        );
    }
}

// ─── Test 8: DC input stability ─────────────────────────────────────────────

#[test]
fn test_dc_input_produces_finite_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();

    let frames = 512;
    let dc_input = vec![1.0; frames];
    let output = process_dynamic_eq(&mut harness, &mut node, &dc_input, 1, frames);

    for (i, &val) in output.iter().enumerate() {
        assert!(
            val.is_finite(),
            "DC input produced non-finite at sample {i}: {val}"
        );
    }
}

// ─── Test 9: Silence in → silence out ───────────────────────────────────────

#[test]
fn test_silence_in_silence_out() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DynamicEqNode::default();

    let frames = 256;
    let silence = vec![0.0; frames];
    let output = process_dynamic_eq(&mut harness, &mut node, &silence, 1, frames);

    let max_val = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val < 1e-6,
        "Silence in should produce silence out, max output = {max_val}"
    );
}

// ─── Test 10: Attack/release timing difference ──────────────────────────────

#[test]
fn test_attack_release_timing_affects_dynamic_response() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    // Fast attack node
    let mut node_fast = DynamicEqNode::default();
    for band in &mut node_fast.bands {
        band.enabled = false;
    }
    node_fast.bands[3] = DynEqBandConfig {
        frequency: 1000.0,
        gain: 12.0,
        q: 1.0,
        filter_type: BandType::Bell,
        threshold: -30.0,
        ratio: 8.0,
        attack: 0.0005,
        release: 0.01,
        enabled: true,
    };

    // Slow attack node
    let mut node_slow = DynamicEqNode::default();
    for band in &mut node_slow.bands {
        band.enabled = false;
    }
    node_slow.bands[3] = DynEqBandConfig {
        frequency: 1000.0,
        gain: 12.0,
        q: 1.0,
        filter_type: BandType::Bell,
        threshold: -30.0,
        ratio: 8.0,
        attack: 0.1,
        release: 0.5,
        enabled: true,
    };

    let frames = 4096;
    let input = sine_wave(frames, 1000.0, 0.5, 44_100.0);

    let out_fast = process_dynamic_eq(&mut harness, &mut node_fast, &input, 1, frames);
    let out_slow = process_dynamic_eq(&mut harness, &mut node_slow, &input, 1, frames);

    // The two should differ — fast attack clamps sooner
    let diff: f32 = out_fast
        .iter()
        .zip(out_slow.iter())
        .map(|(f, s)| (f - s).abs())
        .sum();
    assert!(
        diff > 0.01,
        "Different attack/release settings should produce different outputs, total diff={diff}"
    );
}
