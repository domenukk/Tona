use tonband::{graph::GraphNode, modules::oscillator::OscillatorNode};

use crate::harness::TestHarness;

const DEFAULT_FREQ: f32 = 440.0;
const SAMPLE_RATE: usize = 44_100;
const CHANNELS: usize = 2;
/// 100ms of audio at the default sample rate.
const FRAMES_100MS: usize = SAMPLE_RATE / 10;

// Waveform selector values matching the `Waveform` enum order.
const WAVEFORM_SINE: f32 = 0.0;
const WAVEFORM_SAW: f32 = 1.0;
const WAVEFORM_SQUARE: f32 = 2.0;
const WAVEFORM_TRIANGLE: f32 = 3.0;

/// Tolerance for zero-crossing count comparisons (allows small jitter
/// from parameter smoothing and `PolyBLEP` corrections).
const CROSSING_TOLERANCE: u32 = 4;

#[test]
fn test_oscillator_generates_output() {
    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));

    let inputs = vec![];
    let outputs = harness.process(&mut osc, inputs, 100);

    assert_eq!(outputs.len(), 1);
    let output_value = &outputs[0];

    assert!(!TestHarness::is_silent(output_value));
    let max_amp = TestHarness::max_amplitude(output_value);
    assert!(max_amp > 0.0);
    assert!(max_amp <= 1.0);
}

/// Verify frequency accuracy by counting zero crossings in a 1-second buffer.
/// A sine wave at frequency F has 2*F zero crossings per second.
#[test]
fn test_oscillator_sine_frequency_accuracy() {
    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));
    // waveform=0 is Sine (default)

    let outputs = harness.process(&mut osc, vec![], SAMPLE_RATE);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Count zero crossings on channel 0 (stereo, so step by CHANNELS)
    let mut crossings = 0u32;
    for i in 1..SAMPLE_RATE {
        let prev = data[(i - 1) * CHANNELS];
        let curr = data[i * CHANNELS];
        if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
            crossings += 1;
        }
    }

    // Expected ~880 zero crossings (2 per cycle * 440 cycles)
    let expected = (DEFAULT_FREQ * 2.0) as u32;
    assert!(
        crossings.abs_diff(expected) <= CROSSING_TOLERANCE,
        "Sine at {DEFAULT_FREQ}Hz: expected ~{expected} zero crossings, got {crossings}"
    );
}

/// Verify Saw waveform generates output with the right characteristics:
/// spans from approximately -1.0 to +1.0.
#[test]
fn test_oscillator_saw_waveform() {
    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));
    osc.set_parameter("waveform", harness.create_control(WAVEFORM_SAW));

    let outputs = harness.process(&mut osc, vec![], FRAMES_100MS);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let ch0: Vec<f32> = data.iter().step_by(CHANNELS).copied().collect();
    let max_val = ch0.iter().fold(f32::MIN, |a, &b| a.max(b));
    let min_val = ch0.iter().fold(f32::MAX, |a, &b| a.min(b));

    // Saw should span roughly -1 to 1
    assert!(max_val > 0.8, "Saw max should be near 1.0, got {max_val}");
    assert!(min_val < -0.8, "Saw min should be near -1.0, got {min_val}");
}

/// Verify Square waveform characteristics: most samples near ±1.0,
/// with smooth `PolyBLEP` transitions at edges, and correct frequency.
#[test]
fn test_oscillator_square_waveform() {
    // PolyBLEP anti-aliasing smooths transition edges, so not every
    // sample is exactly ±1.0. Verify that the vast majority are close.
    const BLEP_TOLERANCE: f32 = 0.05;
    const MIN_NEAR_ONE_RATIO: f64 = 0.90;

    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));
    osc.set_parameter("waveform", harness.create_control(WAVEFORM_SQUARE));

    let outputs = harness.process(&mut osc, vec![], SAMPLE_RATE);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let ch0: Vec<f32> = data.iter().step_by(CHANNELS).copied().collect();

    let near_one_count = ch0
        .iter()
        .filter(|&&v| (v.abs() - 1.0).abs() < BLEP_TOLERANCE)
        .count();
    let ratio = near_one_count as f64 / ch0.len() as f64;
    assert!(
        ratio > MIN_NEAR_ONE_RATIO,
        "At least {:.0}% of square samples should be near ±1.0, got {:.1}%",
        MIN_NEAR_ONE_RATIO * 100.0,
        ratio * 100.0
    );

    // Verify the signal spans the full range
    let max_val = ch0.iter().fold(f32::MIN, |a, &b| a.max(b));
    let min_val = ch0.iter().fold(f32::MAX, |a, &b| a.min(b));
    assert!(
        max_val > 0.9,
        "Square max should be near 1.0, got {max_val}"
    );
    assert!(
        min_val < -0.9,
        "Square min should be near -1.0, got {min_val}"
    );

    // Verify frequency via zero crossings (2 per cycle)
    let mut crossings = 0u32;
    for i in 1..ch0.len() {
        if (ch0[i - 1] >= 0.0 && ch0[i] < 0.0) || (ch0[i - 1] < 0.0 && ch0[i] >= 0.0) {
            crossings += 1;
        }
    }
    let expected = (DEFAULT_FREQ * 2.0) as u32;
    assert!(
        crossings.abs_diff(expected) <= CROSSING_TOLERANCE,
        "Square at {DEFAULT_FREQ}Hz: expected ~{expected} zero crossings, got {crossings}"
    );
}

/// Verify Triangle waveform characteristics: spans -1 to 1, is continuous.
#[test]
fn test_oscillator_triangle_waveform() {
    const CONTINUITY_MARGIN: f32 = 1.5; // 50% margin for smoothing/interpolation

    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));
    osc.set_parameter("waveform", harness.create_control(WAVEFORM_TRIANGLE));

    let outputs = harness.process(&mut osc, vec![], FRAMES_100MS);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let ch0: Vec<f32> = data.iter().step_by(CHANNELS).copied().collect();
    let max_val = ch0.iter().fold(f32::MIN, |a, &b| a.max(b));
    let min_val = ch0.iter().fold(f32::MAX, |a, &b| a.min(b));

    // Triangle should span roughly -1 to 1
    assert!(
        max_val > 0.8,
        "Triangle max should be near 1.0, got {max_val}"
    );
    assert!(
        min_val < -0.8,
        "Triangle min should be near -1.0, got {min_val}"
    );

    // Triangle should be continuous: adjacent samples shouldn't jump too far
    let samples_per_cycle = SAMPLE_RATE as f32 / DEFAULT_FREQ; // ~100.2
    let max_step = 4.0 / samples_per_cycle; // Max slope = 4/period_samples
    let allowed_step = max_step * CONTINUITY_MARGIN;

    for i in 1..ch0.len() {
        let diff = (ch0[i] - ch0[i - 1]).abs();
        assert!(
            diff < allowed_step,
            "Triangle discontinuity at sample {i}: diff={diff}, max allowed={allowed_step}"
        );
    }
}

/// Verify that frequency changes are reflected in the output.
#[test]
fn test_oscillator_frequency_ramp_sensitivity() {
    const FREQ_LOW: f32 = 220.0;
    const FREQ_HIGH: f32 = 880.0;
    const EXPECTED_RATIO: f64 = FREQ_HIGH as f64 / FREQ_LOW as f64; // 4.0

    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    // Start at FREQ_LOW
    osc.set_parameter("freq", harness.create_control(FREQ_LOW));
    let out_low = harness.process(&mut osc, vec![], SAMPLE_RATE);
    let data_low = TestHarness::get_audio_data(&out_low[0]);

    // Now at FREQ_HIGH
    osc.set_parameter("freq", harness.create_control(FREQ_HIGH));
    let out_high = harness.process(&mut osc, vec![], SAMPLE_RATE);
    let data_high = TestHarness::get_audio_data(&out_high[0]);

    // Count zero crossings for each
    let count_crossings = |data: &[f32]| -> u32 {
        let mut crossings = 0u32;
        for i in 1..(data.len() / CHANNELS) {
            let prev = data[(i - 1) * CHANNELS];
            let curr = data[i * CHANNELS];
            if (prev >= 0.0 && curr < 0.0) || (prev < 0.0 && curr >= 0.0) {
                crossings += 1;
            }
        }
        crossings
    };

    let crossings_low = count_crossings(&data_low);
    let crossings_high = count_crossings(&data_high);

    // Expect ~4x crossing ratio; 0.1 tolerance for parameter smoothing.
    let ratio = f64::from(crossings_high) / f64::from(crossings_low);
    assert!(
        (ratio - EXPECTED_RATIO).abs() < 0.1,
        "Expected ratio ~{EXPECTED_RATIO} for {FREQ_HIGH}/{FREQ_LOW}Hz, got {ratio} (crossings: low={crossings_low}, high={crossings_high})"
    );
}

#[test]
fn bench_oscillator() {
    use std::time::Instant;

    const BENCH_ITERS: u32 = 10_000;
    const BENCH_FRAMES: usize = 64;

    let mut harness = TestHarness::new();
    let mut osc = OscillatorNode::default();

    osc.set_parameter("freq", harness.create_control(DEFAULT_FREQ));
    osc.set_parameter("waveform", harness.create_control(WAVEFORM_SINE));

    let start = Instant::now();
    for _ in 0..BENCH_ITERS {
        harness.process(&mut osc, vec![], BENCH_FRAMES);
    }
    let duration = start.elapsed();

    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(BENCH_ITERS);
    println!("Benchmarking OscillatorNode (Sine)...");
    println!("{BENCH_ITERS} blocks processed in {duration:?}");
    println!("Average time per {BENCH_FRAMES}-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / BENCH_FRAMES as f64
    );
}
