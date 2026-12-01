//! R2 — Audio artifact detection tests.
//!
//! Extends click/pop detection to ALL high-risk DSP modules (not just Oscillator),
//! adds parameter-sweep zipper noise detection, NaN/Inf propagation checks, and
//! denormal-after-silence verification.

mod harness;

use harness::TestHarness;
use tonband::{
    graph::{DataValue, GraphNode},
    modules::{
        chorus::ChorusNode, compressor::CompressorNode, delay::DelayNode,
        distortion::DistortionNode, flanger::FlangerNode, limiter::LimiterNode, phaser::PhaserNode,
        reverb::ReverbNode,
    },
};

// ─── Helpers ────────────────────────────────────────────────────────

/// Generate interleaved stereo sine wave data at the given frequency.
fn sine_wave(freq: f32, sample_rate: f32, frames: usize, channels: usize) -> Vec<f32> {
    let mut data = vec![0.0_f32; frames * channels];
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        let val = (2.0 * core::f32::consts::PI * freq * t).sin();
        for ch in 0..channels {
            data[i * channels + ch] = val;
        }
    }
    data
}

/// Detect clicks/pops as energy spikes in the signal.
/// Returns sample indices where the absolute sample-to-sample delta exceeds
/// `threshold` within a single channel.
fn detect_clicks(output: &[f32], channels: usize, threshold: f32) -> Vec<usize> {
    let mut click_positions = Vec::new();
    let total_frames = output.len() / channels.max(1);
    for ch in 0..channels {
        for frame in 1..total_frames {
            let prev = output[(frame - 1) * channels + ch];
            let curr = output[frame * channels + ch];
            let diff = (curr - prev).abs();
            if diff > threshold {
                click_positions.push(frame);
            }
        }
    }
    click_positions
}

/// Check if any sample is a denormal (non-zero subnormal float).
/// Uses the actual f32 minimum positive normal (1.175e-38) as the boundary.
fn has_denormals(samples: &[f32]) -> bool {
    samples
        .iter()
        .any(|&x| x != 0.0 && x.abs() < f32::MIN_POSITIVE)
}

// ─── 1a. Multi-Module Click/Pop Detection ───────────────────────────

/// Process 10 seconds of continuous sine wave through a module and check for
/// discontinuities exceeding the threshold.
fn click_pop_test_for_module(
    node: &mut dyn GraphNode,
    harness: &mut TestHarness,
    inputs_fn: impl Fn(&mut TestHarness, &[f32]) -> Vec<DataValue>,
    threshold: f32,
    module_name: &str,
) {
    let sample_rate = 44100.0_f32;
    let channels = 2;
    let frames_per_block = 256;
    let duration_secs = 10.0;
    let total_blocks =
        ((sample_rate as f64 * duration_secs) / frames_per_block as f64).ceil() as usize;

    let mut all_samples: Vec<f32> = Vec::with_capacity(total_blocks * frames_per_block * channels);

    for _ in 0..total_blocks {
        let data = sine_wave(440.0, sample_rate, frames_per_block, channels);
        let inputs = inputs_fn(harness, &data);
        let outputs = harness.process(node, inputs, frames_per_block);
        if let Some(audio) = outputs.first() {
            let data = TestHarness::get_audio_data(audio);
            all_samples.extend_from_slice(&data);
        }
    }

    let clicks = detect_clicks(&all_samples, channels, threshold);
    assert!(
        clicks.is_empty(),
        "[{module_name}] Detected {} clicks/pops above threshold {threshold} — \
         first at frame {}",
        clicks.len(),
        // NOLINT: diagnostic message only; reports the first offending frame, or 0 when the (asserted-empty) list is empty.
        clicks.first().copied().unwrap_or(0),
    );
}

#[test]
fn test_click_pop_delay_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = DelayNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(0.3),  // time
                h.create_control(0.5),  // feedback
                h.create_control(0.5),  // mix
                h.create_control(0.0),  // mode: Normal
                h.create_control(1.0),  // spread
                h.create_control(0.0),  // pitch
                h.create_control(0.05), // size
            ]
        },
        0.5, // threshold: generous for delay (feedback adds energy)
        "DelayNode",
    );
}

#[test]
fn test_click_pop_phaser_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = PhaserNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(0.5), // rate
                h.create_control(0.5), // depth
                h.create_control(0.5), // feedback
                h.create_control(4.0), // stages
            ]
        },
        0.5,
        "PhaserNode",
    );
}

#[test]
fn test_click_pop_flanger_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = FlangerNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(0.5), // rate
                h.create_control(0.5), // depth
                h.create_control(0.5), // feedback
                h.create_control(0.5), // mix
            ]
        },
        0.5,
        "FlangerNode",
    );
}

#[test]
fn test_click_pop_compressor_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = CompressorNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(-20.0), // threshold
                h.create_control(4.0),   // ratio
                h.create_control(0.01),  // attack
                h.create_control(0.1),   // release
                h.create_control(6.0),   // knee
                h.create_control(0.0),   // makeup
            ]
        },
        0.5,
        "CompressorNode",
    );
}

#[test]
fn test_click_pop_limiter_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = LimiterNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(-3.0), // ceiling
                h.create_control(0.1),  // release
            ]
        },
        0.5,
        "LimiterNode",
    );
}

#[test]
fn test_click_pop_chorus_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = ChorusNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(1.0), // rate
                h.create_control(0.5), // depth
                h.create_control(0.5), // mix
            ]
        },
        0.5,
        "ChorusNode",
    );
}

#[test]
fn test_click_pop_distortion_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = DistortionNode::default();
    // Use very low drive (0.1) — high drive intentionally produces sharp
    // waveshaping transitions that aren't "clicks" in the traditional sense.
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(0.1), // very low drive
                h.create_control(0.5), // mix
                h.create_control(1.0), // gain
            ]
        },
        1.5, // threshold: very generous — distortion adds harmonics even at low drive
        "DistortionNode",
    );
}

#[test]
fn test_click_pop_reverb_node() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = ReverbNode::default();
    click_pop_test_for_module(
        &mut node,
        &mut harness,
        |h, data| {
            vec![
                h.create_audio(data, 2),
                h.create_control(0.5), // mix
                h.create_control(0.5), // decay
                h.create_control(0.5), // damping
            ]
        },
        0.5,
        "ReverbNode",
    );
}

// ─── 1b. Parameter Sweep Zipper Noise Detection ────────────────────

/// Configuration for a parameter sweep test.
struct SweepConfig<'a> {
    param_start: f32,
    param_end: f32,
    sweep_frames: usize,
    max_delta: f32,
    channels: usize,
    module_name: &'a str,
}

/// Sweep a key parameter from `start` to `end` over `sweep_frames` and check
/// that the max sample-to-sample delta stays below `max_delta`.
fn parameter_sweep_test(
    node: &mut dyn GraphNode,
    harness: &mut TestHarness,
    make_inputs: impl Fn(&mut TestHarness, &[f32], f32) -> Vec<DataValue>,
    cfg: &SweepConfig<'_>,
) {
    let sample_rate = 44100.0_f32;
    let block_size = 64;
    let total_blocks = cfg.sweep_frames / block_size;

    let mut prev_sample = [0.0_f32; 2]; // per-channel
    let mut max_observed_delta = 0.0_f32;

    for block_idx in 0..total_blocks {
        let t = block_idx as f32 / total_blocks as f32;
        let param_val = cfg.param_start + (cfg.param_end - cfg.param_start) * t;

        let data = sine_wave(440.0, sample_rate, block_size, cfg.channels);
        let inputs = make_inputs(harness, &data, param_val);
        let outputs = harness.process(node, inputs, block_size);

        if let Some(audio) = outputs.first() {
            let audio_data = TestHarness::get_audio_data(audio);
            let total_frames = audio_data.len() / cfg.channels;

            for frame in 0..total_frames {
                for (ch, prev) in prev_sample.iter_mut().enumerate().take(cfg.channels.min(2)) {
                    let idx = frame * cfg.channels + ch;
                    let curr = audio_data[idx];
                    if block_idx > 0 || frame > 0 {
                        let delta = (curr - *prev).abs();
                        if delta > max_observed_delta {
                            max_observed_delta = delta;
                        }
                    }
                    *prev = curr;
                }
            }
        }
    }

    assert!(
        max_observed_delta < cfg.max_delta,
        "[{}] Parameter sweep produced zipper noise: \
         max delta {max_observed_delta:.6} exceeds threshold {}",
        cfg.module_name,
        cfg.max_delta,
    );
}

#[test]
fn test_zipper_delay_time_sweep() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = DelayNode::default();
    // Warm up with a few blocks first
    for _ in 0..5 {
        let data = sine_wave(440.0, 44100.0, 64, 2);
        let inputs = vec![
            harness.create_audio(&data, 2),
            harness.create_control(0.1),
            harness.create_control(0.3),
            harness.create_control(0.5),
            harness.create_control(0.0),
            harness.create_control(1.0),
            harness.create_control(0.0),
            harness.create_control(0.05),
        ];
        harness.process(&mut node, inputs, 64);
    }
    parameter_sweep_test(
        &mut node,
        &mut harness,
        |h, data, time_val| {
            vec![
                h.create_audio(data, 2),
                h.create_control(time_val.clamp(0.01, 2.0)), // sweep delay time
                h.create_control(0.3),                       // feedback
                h.create_control(0.5),                       // mix
                h.create_control(0.0),                       // mode
                h.create_control(1.0),                       // spread
                h.create_control(0.0),                       // pitch
                h.create_control(0.05),                      // size
            ]
        },
        &SweepConfig {
            param_start: 0.01,
            param_end: 1.0,
            sweep_frames: 4410,
            max_delta: 1.5,
            channels: 2,
            module_name: "DelayNode time sweep",
        },
    );
}

#[test]
fn test_zipper_compressor_threshold_sweep() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = CompressorNode::default();
    parameter_sweep_test(
        &mut node,
        &mut harness,
        |h, data, threshold| {
            vec![
                h.create_audio(data, 2),
                h.create_control(threshold), // sweep threshold
                h.create_control(4.0),       // ratio
                h.create_control(0.01),      // attack
                h.create_control(0.1),       // release
                h.create_control(6.0),       // knee
                h.create_control(0.0),       // makeup
            ]
        },
        &SweepConfig {
            param_start: -60.0,
            param_end: -6.0,
            sweep_frames: 4410,
            max_delta: 1.5,
            channels: 2,
            module_name: "CompressorNode threshold sweep",
        },
    );
}

#[test]
fn test_zipper_reverb_mix_sweep() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = ReverbNode::default();
    parameter_sweep_test(
        &mut node,
        &mut harness,
        |h, data, mix| {
            vec![
                h.create_audio(data, 2),
                h.create_control(mix), // sweep mix
                h.create_control(0.5), // decay
                h.create_control(0.5), // damping
            ]
        },
        &SweepConfig {
            param_start: 0.0,
            param_end: 1.0,
            sweep_frames: 4410,
            max_delta: 1.5,
            channels: 2,
            module_name: "ReverbNode mix sweep",
        },
    );
}

#[test]
fn test_zipper_distortion_drive_sweep() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44100.0)
        .with_channels(2);
    harness.set_playing(false);
    let mut node = DistortionNode::default();
    parameter_sweep_test(
        &mut node,
        &mut harness,
        |h, data, drive| {
            vec![
                h.create_audio(data, 2),
                h.create_control(drive), // sweep drive
                h.create_control(1.0),   // mix
                h.create_control(1.0),   // gain
            ]
        },
        &SweepConfig {
            param_start: 0.0,
            param_end: 1.0,
            sweep_frames: 4410,
            max_delta: 1.5,
            channels: 2,
            module_name: "DistortionNode drive sweep",
        },
    );
}

// ─── 1c. NaN/Inf Propagation Tests ─────────────────────────────────

/// Process multiple signals through a module and verify no NaN/Inf in output.
fn nan_inf_propagation_test(
    node: &mut dyn GraphNode,
    harness: &mut TestHarness,
    inputs_fn: impl Fn(&mut TestHarness, &[f32]) -> Vec<DataValue>,
    channels: usize,
    module_name: &str,
) {
    let sample_rate = 44100.0_f32;
    let frames_per_block = 256;
    let total_blocks = 170; // ~10s at 256 frames/block at 44100Hz

    // Test with sine wave
    for _ in 0..total_blocks {
        let data = sine_wave(440.0, sample_rate, frames_per_block, channels);
        let inputs = inputs_fn(harness, &data);
        let outputs = harness.process(node, inputs, frames_per_block);
        if let Some(audio) = outputs.first() {
            let audio_data = TestHarness::get_audio_data(audio);
            for (i, &sample) in audio_data.iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "[{module_name}] NaN/Inf at sample {i} (sine input)"
                );
            }
        }
    }

    // Test with impulse signal
    let mut impulse = vec![0.0_f32; frames_per_block * channels];
    for sample in impulse.iter_mut().take(channels) {
        *sample = 1.0;
    }
    let inputs = inputs_fn(harness, &impulse);
    let outputs = harness.process(node, inputs, frames_per_block);
    if let Some(audio) = outputs.first() {
        let audio_data = TestHarness::get_audio_data(audio);
        for (i, &sample) in audio_data.iter().enumerate() {
            assert!(
                sample.is_finite(),
                "[{module_name}] NaN/Inf at sample {i} (impulse input)"
            );
        }
    }

    // Test with silence→signal→silence
    let silence = vec![0.0_f32; frames_per_block * channels];
    for _ in 0..20 {
        let inputs = inputs_fn(harness, &silence);
        harness.process(node, inputs, frames_per_block);
    }
    let signal = sine_wave(1000.0, sample_rate, frames_per_block, channels);
    let inputs = inputs_fn(harness, &signal);
    let outputs = harness.process(node, inputs, frames_per_block);
    if let Some(audio) = outputs.first() {
        let audio_data = TestHarness::get_audio_data(audio);
        for (i, &sample) in audio_data.iter().enumerate() {
            assert!(
                sample.is_finite(),
                "[{module_name}] NaN/Inf at sample {i} (silence→signal transition)"
            );
        }
    }
    for _ in 0..20 {
        let inputs = inputs_fn(harness, &silence);
        let outputs = harness.process(node, inputs, frames_per_block);
        if let Some(audio) = outputs.first() {
            let audio_data = TestHarness::get_audio_data(audio);
            for (i, &sample) in audio_data.iter().enumerate() {
                assert!(
                    sample.is_finite(),
                    "[{module_name}] NaN/Inf at sample {i} (signal→silence transition)"
                );
            }
        }
    }
}

macro_rules! nan_inf_test {
    ($test_name:ident, $NodeType:ty, $channels:expr, $inputs_fn:expr) => {
        #[test]
        fn $test_name() {
            let mut harness = TestHarness::new()
                .with_sample_rate(44100.0)
                .with_channels($channels);
            harness.set_playing(false);
            let mut node = <$NodeType>::default();
            nan_inf_propagation_test(
                &mut node,
                &mut harness,
                $inputs_fn,
                $channels,
                stringify!($NodeType),
            );
        }
    };
}

nan_inf_test!(
    test_nan_inf_delay,
    DelayNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.3),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.0),
            h.create_control(1.0),
            h.create_control(0.0),
            h.create_control(0.05),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_phaser,
    PhaserNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(4.0),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_flanger,
    FlangerNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_compressor,
    CompressorNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(-20.0),
            h.create_control(4.0),
            h.create_control(0.01),
            h.create_control(0.1),
            h.create_control(6.0),
            h.create_control(0.0),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_limiter,
    LimiterNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(-3.0),
            h.create_control(0.1),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_chorus,
    ChorusNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(1.0),
            h.create_control(0.5),
            h.create_control(0.5),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_distortion,
    DistortionNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(1.0),
            h.create_control(1.0),
        ]
    }
);

nan_inf_test!(
    test_nan_inf_reverb,
    ReverbNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
        ]
    }
);

// ─── 1d. Denormal After Silence Tests ──────────────────────────────

/// For stateful modules: process signal, then silence, verify no denormals.
fn denormal_after_silence_test(
    node: &mut dyn GraphNode,
    harness: &mut TestHarness,
    inputs_fn: impl Fn(&mut TestHarness, &[f32]) -> Vec<DataValue>,
    channels: usize,
    module_name: &str,
) {
    let sample_rate = 44100.0_f32;
    let frames_per_block = 256;

    // Phase 1: Process 1000 frames of signal (4 blocks × 256 frames)
    for _ in 0..4 {
        let data = sine_wave(440.0, sample_rate, frames_per_block, channels);
        let inputs = inputs_fn(harness, &data);
        harness.process(node, inputs, frames_per_block);
    }

    // Phase 2: Process 10000 frames of silence (40 blocks × 256 frames)
    let silence = vec![0.0_f32; frames_per_block * channels];
    for block_idx in 0..40 {
        let inputs = inputs_fn(harness, &silence);
        let outputs = harness.process(node, inputs, frames_per_block);
        if let Some(audio) = outputs.first() {
            let audio_data = TestHarness::get_audio_data(audio);
            assert!(
                !has_denormals(&audio_data),
                "[{module_name}] Denormal samples detected in silence block {block_idx}"
            );
        }
    }
}

macro_rules! denormal_test {
    ($test_name:ident, $NodeType:ty, $channels:expr, $inputs_fn:expr) => {
        #[test]
        fn $test_name() {
            let mut harness = TestHarness::new()
                .with_sample_rate(44100.0)
                .with_channels($channels);
            harness.set_playing(false);
            let mut node = <$NodeType>::default();
            denormal_after_silence_test(
                &mut node,
                &mut harness,
                $inputs_fn,
                $channels,
                stringify!($NodeType),
            );
        }
    };
}

denormal_test!(
    test_denormal_delay,
    DelayNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.3),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.0),
            h.create_control(1.0),
            h.create_control(0.0),
            h.create_control(0.05),
        ]
    }
);

denormal_test!(
    test_denormal_reverb,
    ReverbNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.8),
            h.create_control(0.5),
        ]
    }
);

denormal_test!(
    test_denormal_compressor,
    CompressorNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(-20.0),
            h.create_control(4.0),
            h.create_control(0.01),
            h.create_control(0.1),
            h.create_control(6.0),
            h.create_control(0.0),
        ]
    }
);

denormal_test!(
    test_denormal_limiter,
    LimiterNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(-3.0),
            h.create_control(0.1),
        ]
    }
);

denormal_test!(
    test_denormal_phaser,
    PhaserNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(4.0),
        ]
    }
);

denormal_test!(
    test_denormal_flanger,
    FlangerNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
            h.create_control(0.5),
        ]
    }
);

denormal_test!(
    test_denormal_chorus,
    ChorusNode,
    2,
    |h: &mut TestHarness, data: &[f32]| {
        vec![
            h.create_audio(data, 2),
            h.create_control(1.0),
            h.create_control(0.5),
            h.create_control(0.5),
        ]
    }
);

// ─── NaN fence verification (validates the P0/P1 code fixes) ───────

/// Verify that `DelayNode`'s NaN fence prevents NaN from persisting in the buffer.
#[test]
fn test_delay_nan_fence_prevents_persistence() {
    use tonband::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext};

    let mut node = DelayNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Inject NaN into the delay input for one block
    let mut nan_buf = pool.get_audio_buffer(64, 1);
    for sample in nan_buf.as_raw_mut() {
        *sample = f32::NAN;
    }
    let batch = DataBatch::new(vec![
        DataValue::Audio(nan_buf),
        DataValue::Control(0.1),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.0),
        DataValue::Control(1.0),
        DataValue::Control(0.0),
        DataValue::Control(0.05),
    ]);
    node.process_buffer(batch, 64, &mut pool, &ctx);

    // Now process clean signal and verify NaN doesn't persist
    for _ in 0..20 {
        let mut clean_buf = pool.get_audio_buffer(64, 1);
        for sample in clean_buf.as_raw_mut() {
            *sample = 0.5;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(clean_buf),
            DataValue::Control(0.1),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.05),
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        // After the NaN fence, the delay buffer should not contain NaN
        // and output should converge to finite values
        let nan_count = out_buf.as_raw().iter().filter(|s| !s.is_finite()).count();
        // With the NaN fence in place, output should be finite
        assert_eq!(
            nan_count, 0,
            "DelayNode NaN fence should prevent NaN persistence in buffer"
        );
    }
}

/// Verify that `PhaserNode`'s `AllPassFilter` NaN guard prevents NaN from persisting.
#[test]
fn test_phaser_nan_guard_prevents_persistence() {
    use tonband::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext};

    let mut node = PhaserNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Inject NaN into phaser input
    let mut nan_buf = pool.get_audio_buffer(64, 1);
    for sample in nan_buf.as_raw_mut() {
        *sample = f32::NAN;
    }
    let batch = DataBatch::new(vec![
        DataValue::Audio(nan_buf),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(4.0),
    ]);
    node.process_buffer(batch, 64, &mut pool, &ctx);

    // Process clean signal: NaN should not persist in all-pass state
    for _ in 0..10 {
        let mut clean_buf = pool.get_audio_buffer(64, 1);
        for sample in clean_buf.as_raw_mut() {
            *sample = 0.5;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(clean_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.0), // zero feedback to isolate all-pass recovery
            DataValue::Control(4.0),
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        let nan_count = out_buf.as_raw().iter().filter(|s| !s.is_finite()).count();
        assert_eq!(
            nan_count, 0,
            "PhaserNode NaN guard should prevent NaN persistence in all-pass state"
        );
    }
}

/// Verify that `FlangerNode`'s NaN guard prevents NaN from persisting in buffer.
#[test]
fn test_flanger_nan_guard_prevents_persistence() {
    use tonband::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext};

    let mut node = FlangerNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 44100.0,
        ..ProcessContext::default()
    };

    // Inject NaN
    let mut nan_buf = pool.get_audio_buffer(64, 1);
    for sample in nan_buf.as_raw_mut() {
        *sample = f32::NAN;
    }
    let batch = DataBatch::new(vec![
        DataValue::Audio(nan_buf),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
        DataValue::Control(0.5),
    ]);
    node.process_buffer(batch, 64, &mut pool, &ctx);

    // Process clean signal: NaN should not persist
    for _ in 0..10 {
        let mut clean_buf = pool.get_audio_buffer(64, 1);
        for sample in clean_buf.as_raw_mut() {
            *sample = 0.5;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(clean_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        let nan_count = out_buf.as_raw().iter().filter(|s| !s.is_finite()).count();
        assert_eq!(
            nan_count, 0,
            "FlangerNode NaN guard should prevent NaN persistence in buffer"
        );
    }
}
