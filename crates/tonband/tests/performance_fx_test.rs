#![cfg(feature = "all_modules")]

//! E2E tests for `PerformanceFxNode` DSP — §6 Perform Mode coverage.
//!
//! Every effect is verified to produce:
//!   1. Non-silent output (energy > threshold)
//!   2. Output distinct from the dry (unprocessed) signal
//!
//! Effects under test: stutter, tape stop, reverse, filter sweep (highpass),
//! bitcrush, gate, pitch rise, avalanche/wash, and combined-effects scenarios.

use tonband::{graph::GraphNode, modules::performance_fx::PerformanceFxNode};

mod harness;
use harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const TEST_FREQ_HZ: f32 = 440.0;
const WARMUP_FRAMES: usize = 4096;
const STANDARD_FRAMES: usize = 4096;

/// Minimum RMS energy to consider a buffer "non-silent".
const SILENCE_THRESHOLD: f32 = 0.001;
/// Minimum fraction of differing samples to consider a signal "distinct".
const DISTINCT_FRACTION: f32 = 0.1;
/// Per-sample difference threshold for the distinctness comparison.
const SAMPLE_DIFF_THRESHOLD: f32 = 0.01;

/// Generate a mono sine wave at `freq` Hz for `frames` samples.
fn generate_sine(frames: usize, freq: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect()
}

/// Generate a frequency chirp that sweeps from `f0` to `f1` Hz over `frames`.
/// Useful because a repeating stutter segment diverges from the evolving chirp.
fn generate_chirp(frames: usize, f0: f32, f1: f32) -> Vec<f32> {
    let mut phase = 0.0_f32;
    (0..frames)
        .map(|i| {
            let t = i as f32 / frames as f32;
            let freq = f0 + t * (f1 - f0);
            phase += freq / SAMPLE_RATE;
            (phase * core::f32::consts::TAU).sin()
        })
        .collect()
}

/// RMS energy of a buffer.
fn rms_energy(buf: &[f32]) -> f32 {
    let sum: f32 = buf.iter().map(|x| x * x).sum();
    (sum / buf.len() as f32).sqrt()
}

/// Count how many corresponding samples differ by more than `threshold`.
fn count_differing_samples(a: &[f32], b: &[f32], threshold: f32) -> usize {
    a.iter()
        .zip(b.iter())
        .filter(|&(&x, &y)| (x - y).abs() > threshold)
        .count()
}

/// Assert that `output` is non-silent and distinct from `dry_input`.
fn assert_non_silent_and_distinct(output: &[f32], dry_input: &[f32], effect_name: &str) {
    let energy = rms_energy(output);
    assert!(
        energy > SILENCE_THRESHOLD,
        "{effect_name}: output is silent (energy={energy})"
    );

    let min_len = output.len().min(dry_input.len());
    let diff_count = count_differing_samples(
        &output[..min_len],
        &dry_input[..min_len],
        SAMPLE_DIFF_THRESHOLD,
    );
    let required = (min_len as f32 * DISTINCT_FRACTION) as usize;
    assert!(
        diff_count > required,
        "{effect_name}: output not distinct from dry ({diff_count}/{min_len} differ, need >{required})"
    );
}

/// Prime the node's internal buffers (`tape_buffer`, `stutter_buffer`) with audio
/// so that effects reading from those buffers produce meaningful output.
fn prime_buffers(harness: &mut TestHarness, node: &mut PerformanceFxNode, rounds: usize) {
    let data = generate_sine(WARMUP_FRAMES, TEST_FREQ_HZ);
    for _ in 0..rounds {
        let audio_in = harness.create_audio(&data, 1);
        harness.process(node, vec![audio_in], WARMUP_FRAMES);
    }
}

/// Capture the dry (bypass) output for comparison.
fn capture_dry(harness: &mut TestHarness, input_data: &[f32]) -> Vec<f32> {
    let mut dry_node = PerformanceFxNode::default();
    let audio_in = harness.create_audio(input_data, 1);
    let outputs = harness.process(&mut dry_node, vec![audio_in], input_data.len());
    TestHarness::get_audio_data(&outputs[0])
}

#[test]
fn test_stutter_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;
    harness.set_playing(true);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    // Use a chirp so stuttered (repeating) output clearly differs from evolving input.
    let input_data = generate_chirp(STANDARD_FRAMES, 200.0, 4000.0);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("stutter", harness.create_control(1.0));
    node.set_parameter("stutter_div", harness.create_control(2.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "stutter");
    assert!(node.stutter_active, "Stutter should be active");
}

#[test]
fn test_stutter_division_1_32_note() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;
    harness.set_playing(true);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    let input_data = generate_chirp(STANDARD_FRAMES, 200.0, 4000.0);
    let dry = capture_dry(&mut harness, &input_data);

    // stutter_div > 2.5 selects 1/32 note division
    node.set_parameter("stutter", harness.create_control(1.0));
    node.set_parameter("stutter_div", harness.create_control(3.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "stutter (1/32 note)");
    assert!(node.stutter_active, "Stutter should be active at 1/32 div");
}

#[test]
fn test_tape_stop_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("tape_stop", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "tape_stop");
    assert!(node.tape_active, "Tape should be active");
    assert!(
        node.tape_speed < 1.0,
        "Tape speed should decelerate, got: {}",
        node.tape_speed
    );
}

#[test]
fn test_tape_stop_full_deceleration_approaches_zero() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    // Process 3 seconds to let smooth 0.55 s vinyl-brake curve decay below 0.01 (`exp(-3.0 / 0.55) ≈ 0.0043`).
    node.set_parameter("tape_stop", harness.create_control(1.0));
    let long_frames = 44_100 * 3;
    let input_data = generate_sine(long_frames, TEST_FREQ_HZ);
    let audio_in = harness.create_audio(&input_data, 1);
    harness.process(&mut node, vec![audio_in], long_frames);

    assert!(
        node.tape_speed < 0.01,
        "Tape speed should approach zero after prolonged stop, got: {}",
        node.tape_speed
    );
}

#[test]
fn test_reverse_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    // Use a ramp so forward vs backward is distinguishable.
    let ramp: Vec<f32> = (0..WARMUP_FRAMES)
        .map(|i| i as f32 / WARMUP_FRAMES as f32)
        .collect();
    for _ in 0..4 {
        let audio_in = harness.create_audio(&ramp, 1);
        harness.process(&mut node, vec![audio_in], WARMUP_FRAMES);
    }

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("reverse", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "reverse");
}

#[test]
fn test_filter_sweep_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Use a low-frequency tone so the sweeping highpass (starting at 20 Hz) has
    // a strong attenuating effect as the cutoff rises above the signal freq.
    let input_data = generate_sine(STANDARD_FRAMES, 100.0);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("filter_sweep", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "filter_sweep");

    // Verify the filter cutoff has risen from its initial 20 Hz default.
    assert!(
        node.filter_cutoff > 20.0,
        "Filter cutoff should sweep upward, got: {}",
        node.filter_cutoff
    );
}

#[test]
fn test_filter_sweep_attenuates_low_frequencies() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();

    // Process 1 second of 100 Hz tone with sweep engaged — cutoff sweeps up to ~6.8 kHz.
    let long_frames = 44_100;
    let input_data = generate_sine(long_frames, 100.0);

    node.set_parameter("filter_sweep", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], long_frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // The late portion should be attenuated relative to the input.
    let late_start = long_frames * 3 / 4;
    let input_rms = rms_energy(&input_data[late_start..]);
    let output_rms = rms_energy(&out_data[late_start..]);
    assert!(
        output_rms < input_rms * 0.8,
        "Highpass sweep should attenuate 100 Hz late in sweep (input: {input_rms}, output: {output_rms})"
    );
}

#[test]
fn test_bitcrush_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("bitcrush", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "bitcrush");
}

#[test]
fn test_bitcrush_reduces_unique_values() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);

    // Dry pass
    let mut dry_node = PerformanceFxNode::default();
    let dry_in = harness.create_audio(&input_data, 1);
    let dry_out = harness.process(&mut dry_node, vec![dry_in], STANDARD_FRAMES);
    let dry_data = TestHarness::get_audio_data(&dry_out[0]);

    // Bitcrushed pass
    let mut crush_node = PerformanceFxNode::default();
    crush_node.set_parameter("bitcrush", harness.create_control(1.0));
    let crush_in = harness.create_audio(&input_data, 1);
    let crush_out = harness.process(&mut crush_node, vec![crush_in], STANDARD_FRAMES);
    let crush_data = TestHarness::get_audio_data(&crush_out[0]);

    let unique_dry: std::collections::HashSet<u32> = dry_data.iter().map(|x| x.to_bits()).collect();
    let unique_crush: std::collections::HashSet<u32> =
        crush_data.iter().map(|x| x.to_bits()).collect();
    assert!(
        unique_crush.len() < unique_dry.len(),
        "Bitcrush should quantize (reduce unique values): dry={}, crushed={}",
        unique_dry.len(),
        unique_crush.len()
    );
}

#[test]
fn test_gate_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("gate", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "gate");
}

#[test]
fn test_gate_creates_silence_regions() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);

    node.set_parameter("gate", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let silent_count = out_data.iter().filter(|&&s| s.abs() < 1e-5).count();
    let signal_count = out_data.iter().filter(|&&s| s.abs() > 1e-5).count();
    assert!(
        silent_count > 0 && signal_count > 0,
        "Gate should create alternating signal/silence (silent={silent_count}, signal={signal_count})"
    );
}

#[test]
fn test_pitch_rise_non_silent_and_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("pitch_rise", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "pitch_rise");
    assert!(
        node.pitch_rise_active,
        "Pitch rise should be active after engaging"
    );
    assert!(
        node.pitch_rise_speed > 1.0,
        "Pitch rise speed should accelerate above 1.0, got: {}",
        node.pitch_rise_speed
    );
}

#[test]
fn test_pitch_rise_speed_capped_at_max() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    // Process many frames so pitch_rise_speed hits the cap (4.0).
    node.set_parameter("pitch_rise", harness.create_control(1.0));
    let long_frames = 44_100;
    let input_data = generate_sine(long_frames, TEST_FREQ_HZ);
    let audio_in = harness.create_audio(&input_data, 1);
    harness.process(&mut node, vec![audio_in], long_frames);

    assert!(
        node.pitch_rise_speed <= 4.0,
        "Pitch rise speed should be capped at 4.0, got: {}",
        node.pitch_rise_speed
    );
}

#[test]
fn test_avalanche_wash_non_silent_on_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    let silence = vec![0.0_f32; STANDARD_FRAMES];

    // Pure unprimed silence must remain free of synthetic LFSR white noise.
    node.set_parameter("avalanche", harness.create_control(0.8));
    let unprimed_in = harness.create_audio(&silence, 1);
    let unprimed_out = harness.process(&mut node, vec![unprimed_in], STANDARD_FRAMES);
    assert!(
        rms_energy(&TestHarness::get_audio_data(&unprimed_out[0])) < 1.0e-6,
        "Avalanche wash must not inject synthetic white noise on unprimed silence"
    );

    // Prime the stereo feedback diffuser with musical tone, then verify wash tail rings on silence.
    let tone = generate_sine(WARMUP_FRAMES, TEST_FREQ_HZ);
    let prime_in = harness.create_audio(&tone, 1);
    harness.process(&mut node, vec![prime_in], WARMUP_FRAMES);

    let audio_in = harness.create_audio(&silence, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let energy = rms_energy(&out_data);
    assert!(
        energy > SILENCE_THRESHOLD,
        "Avalanche wash diffuser tail should ring on silent input after audio, got energy: {energy}"
    );
}

#[test]
fn test_avalanche_wash_with_signal_distinct() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("avalanche", harness.create_control(0.8));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "avalanche/wash with signal");
}

#[test]
fn test_bitcrush_and_filter_sweep_combined() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("bitcrush", harness.create_control(1.0));
    node.set_parameter("filter_sweep", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "bitcrush + filter_sweep");
}

#[test]
fn test_gate_and_pitch_rise_combined() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let dry = capture_dry(&mut harness, &input_data);

    node.set_parameter("gate", harness.create_control(1.0));
    node.set_parameter("pitch_rise", harness.create_control(1.0));
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    assert_non_silent_and_distinct(&out_data, &dry, "gate + pitch_rise");
}

#[test]
fn test_bypass_passthrough_is_exact() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PerformanceFxNode::default();
    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, (&inp, &out)) in input_data.iter().zip(out_data.iter()).enumerate() {
        assert!(
            (inp - out).abs() < 1e-5,
            "Bypass sample {i}: input={inp}, output={out}"
        );
    }
}

#[test]
fn test_all_outputs_are_finite() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.transport.bpm = 120.0;
    harness.set_playing(true);

    let mut node = PerformanceFxNode::default();
    prime_buffers(&mut harness, &mut node, 4);

    // Activate every effect simultaneously to stress-test for NaN/Inf.
    node.set_parameter("stutter", harness.create_control(1.0));
    node.set_parameter("tape_stop", harness.create_control(1.0));
    node.set_parameter("bitcrush", harness.create_control(1.0));
    node.set_parameter("filter_sweep", harness.create_control(1.0));
    node.set_parameter("avalanche", harness.create_control(1.0));
    node.set_parameter("reverse", harness.create_control(1.0));
    node.set_parameter("gate", harness.create_control(1.0));
    node.set_parameter("pitch_rise", harness.create_control(1.0));

    let input_data = generate_sine(STANDARD_FRAMES, TEST_FREQ_HZ);
    let audio_in = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut node, vec![audio_in], STANDARD_FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &sample) in out_data.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Sample {i} is not finite: {sample} (all effects active)"
        );
    }
}
