//! Integration tests for the `SaturationNode` module.
//!
//! Tests soft-clip curves, gain staging, frequency response, numerical stability
//! (NaN/denormal/Inf), and edge cases (silence, DC, max amplitude).

use std::f32::consts::PI;

use tonband::{
    graph::{DataBatch, DataValue, GraphNode},
    modules::saturation::SaturationNode,
};

mod harness;
use harness::TestHarness;

/// Configuration for saturation processing in tests.
struct SatConfig {
    drive: f32,
    mix: f32,
    model: f32,
    tone: f32,
    oversample: f32,
}

impl Default for SatConfig {
    fn default() -> Self {
        Self {
            drive: 1.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        }
    }
}

/// Helper: build a `DataBatch` matching the `SaturationNode` input layout.
fn saturation_batch(
    harness: &TestHarness,
    audio_data: &[f32],
    channels: usize,
    cfg: &SatConfig,
) -> DataBatch {
    DataBatch::new(vec![
        harness.create_audio(audio_data, channels),
        DataValue::Control(cfg.drive),
        DataValue::Control(cfg.mix),
        DataValue::Control(cfg.model),
        DataValue::Control(cfg.tone),
        DataValue::Control(cfg.oversample),
    ])
}

/// Helper: process a `SaturationNode` through the test harness and return raw output.
fn process_saturation(
    harness: &mut TestHarness,
    node: &mut SaturationNode,
    audio_data: &[f32],
    channels: usize,
    frames: usize,
    cfg: &SatConfig,
) -> Vec<f32> {
    let batch = saturation_batch(harness, audio_data, channels, cfg);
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

/// Warm up parameter smoothers by running several silent blocks.
fn warm_up_smoothers(harness: &mut TestHarness, node: &mut SaturationNode, cfg: &SatConfig) {
    for _ in 0..60 {
        let silence = vec![0.0; 64 * harness.channels];
        process_saturation(harness, node, &silence, harness.channels, 64, cfg);
    }
}

// ─── Test 1: Tape model soft-clipping bounds ────────────────────────────────

#[test]
fn test_tape_model_soft_clips_within_bounds() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 1024;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin())
        .collect();

    // Tape model (0.0), maximum drive, full wet, flat tone, no oversample
    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 1.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    let max_val = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val <= 1.5,
        "Tape saturation should produce soft-clipped output bounded within [-1.5, 1.5], got max={max_val}"
    );
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Tape output sample {i} is not finite: {s}");
    }
}

// ─── Test 2: Tube model soft-clipping bounds ────────────────────────────────

#[test]
fn test_tube_model_soft_clips_within_bounds() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 1024;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin())
        .collect();

    // Tube model (1.0), maximum drive, full wet, flat tone, no oversample
    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 1.0,
            mix: 1.0,
            model: 1.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    let max_val = output.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_val <= 1.5,
        "Tube saturation should produce soft-clipped output bounded within [-1.5, 1.5], got max={max_val}"
    );
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Tube output sample {i} is not finite: {s}");
    }
}

// ─── Test 3: Silence in → silence out ───────────────────────────────────────

#[test]
fn test_silence_produces_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 256;
    let silence = vec![0.0; frames];

    let output = process_saturation(
        &mut harness,
        &mut node,
        &silence,
        1,
        frames,
        &SatConfig {
            drive: 1.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    for (i, &s) in output.iter().enumerate() {
        assert!(
            s.abs() < 1e-6,
            "Silence in should produce silence out, sample {i} = {s}"
        );
    }
}

// ─── Test 4: DC input produces bounded, non-NaN output ─────────────────────

#[test]
fn test_dc_input_produces_finite_bounded_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 512;

    // DC at full scale
    let dc_input = vec![1.0; frames];
    let output = process_saturation(
        &mut harness,
        &mut node,
        &dc_input,
        1,
        frames,
        &SatConfig {
            drive: 1.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "DC output sample {i} is not finite: {s}");
        assert!(
            s.abs() <= 2.0,
            "DC output sample {i} should be bounded, got {s}"
        );
    }
}

// ─── Test 5: Mix=0 dry passthrough ──────────────────────────────────────────

#[test]
fn test_mix_zero_passes_dry_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    // Warm up smoothers to converge mix from default (1.0) to target (0.0)
    warm_up_smoothers(
        &mut harness,
        &mut node,
        &SatConfig {
            drive: 1.0,
            mix: 0.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    let frames = 128;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
        .collect();

    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 1.0,
            mix: 0.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    for (i, (&inp, &out)) in input.iter().zip(output.iter()).enumerate() {
        assert!(
            (inp - out).abs() < 0.02,
            "Mix=0 should pass dry signal, sample {i}: in={inp}, out={out}"
        );
    }
}

// ─── Test 6: Drive=0 near-unity passthrough ─────────────────────────────────

#[test]
fn test_drive_zero_approximates_unity() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    // Warm up smoothers to converge drive from default (0.5) to 0.0
    warm_up_smoothers(
        &mut harness,
        &mut node,
        &SatConfig {
            drive: 0.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    let frames = 256;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin() * 0.3)
        .collect();

    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 0.0,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    for (i, (&inp, &out)) in input.iter().zip(output.iter()).enumerate() {
        let diff = (inp - out).abs();
        assert!(
            diff < 0.15,
            "Drive=0 should approximately pass signal through, sample {i}: in={inp}, out={out}, diff={diff}"
        );
    }
}

// ─── Test 7: Oversampling produces finite output ────────────────────────────

#[test]
fn test_oversampled_path_produces_finite_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 512;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin() * 0.8)
        .collect();

    // Enable oversampling (1.0)
    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 0.8,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 1.0,
        },
    );

    for (i, &s) in output.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Oversampled output sample {i} is not finite: {s}"
        );
    }
}

// ─── Test 8: Stereo processing stability ────────────────────────────────────

#[test]
fn test_stereo_processing_finite_and_correct_length() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut node = SaturationNode::default();

    let frames = 256;
    let total_samples = frames * 2;
    let input: Vec<f32> = (0..total_samples)
        .map(|i| (i as f32 * 0.01).sin() * 0.5)
        .collect();

    let output = process_saturation(
        &mut harness,
        &mut node,
        &input,
        2,
        frames,
        &SatConfig {
            drive: 0.7,
            mix: 1.0,
            model: 0.0,
            tone: 0.5,
            oversample: 0.0,
        },
    );

    assert_eq!(
        output.len(),
        total_samples,
        "Stereo output should have {total_samples} samples, got {}",
        output.len()
    );
    for (i, &s) in output.iter().enumerate() {
        assert!(s.is_finite(), "Stereo output sample {i} is not finite: {s}");
    }
}

// ─── Test 9: Max amplitude input stability ──────────────────────────────────

#[test]
fn test_max_amplitude_input_stability() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = SaturationNode::default();

    let frames = 256;
    // Alternating +1.0 / -1.0 (worst case for saturation)
    let input: Vec<f32> = (0..frames)
        .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
        .collect();

    for model in [0.0f32, 1.0] {
        let output = process_saturation(
            &mut harness,
            &mut node,
            &input,
            1,
            frames,
            &SatConfig {
                drive: 1.0,
                mix: 1.0,
                model,
                tone: 0.5,
                oversample: 0.0,
            },
        );

        for (i, &s) in output.iter().enumerate() {
            assert!(
                s.is_finite(),
                "Max amplitude input model={model} produced non-finite at sample {i}: {s}"
            );
            assert!(
                s.abs() <= 2.0,
                "Max amplitude input model={model} produced out-of-bounds at sample {i}: {s}"
            );
        }
    }
}

// ─── Test 10: Tone parameter affects frequency balance ──────────────────────

#[test]
fn test_tone_parameter_affects_brightness() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let frames = 2048;
    let input: Vec<f32> = (0..frames)
        .map(|i| (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
        .collect();

    // Process with dark tone (0.0)
    let mut node_dark = SaturationNode::default();
    warm_up_smoothers(
        &mut harness,
        &mut node_dark,
        &SatConfig {
            drive: 0.5,
            mix: 1.0,
            model: 0.0,
            tone: 0.0,
            oversample: 0.0,
        },
    );
    let output_dark = process_saturation(
        &mut harness,
        &mut node_dark,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 0.5,
            mix: 1.0,
            model: 0.0,
            tone: 0.0,
            oversample: 0.0,
        },
    );

    // Process with bright tone (1.0)
    let mut node_bright = SaturationNode::default();
    warm_up_smoothers(
        &mut harness,
        &mut node_bright,
        &SatConfig {
            drive: 0.5,
            mix: 1.0,
            model: 0.0,
            tone: 1.0,
            oversample: 0.0,
        },
    );
    let output_bright = process_saturation(
        &mut harness,
        &mut node_bright,
        &input,
        1,
        frames,
        &SatConfig {
            drive: 0.5,
            mix: 1.0,
            model: 0.0,
            tone: 1.0,
            oversample: 0.0,
        },
    );

    // The dark and bright outputs should differ meaningfully
    let diff_sum: f32 = output_dark
        .iter()
        .zip(output_bright.iter())
        .map(|(d, b)| (d - b).abs())
        .sum();

    assert!(
        diff_sum > 0.1,
        "Tone parameter should produce measurably different outputs: total diff={diff_sum}"
    );
}
