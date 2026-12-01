use tonband::{
    graph::{DataValue, GraphNode},
    modules::bitcrusher::BitcrusherNode,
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

/// Bitcrusher should produce non-silent output when fed audio.
#[test]
fn test_bitcrusher_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Low bit depth should produce quantization artifacts (stepped waveform).
#[test]
fn test_bitcrusher_low_bits_quantize_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();
    node.set_parameter("bits", DataValue::Control(2.0));
    node.set_parameter("downsample", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With 2-bit quantization (4 steps), the output should have fewer unique values
    let mut unique_values: Vec<i32> = out_data.iter().map(|x| (x * 1000.0) as i32).collect();
    unique_values.sort_unstable();
    unique_values.dedup();

    // A smooth sine would have many unique values; 2-bit crushing should produce fewer
    assert!(
        unique_values.len() < signal.len() / 2,
        "2-bit crushing should produce fewer unique values, got {}",
        unique_values.len()
    );
}

/// Higher downsample factor should hold samples longer, creating staircase effect.
#[test]
fn test_bitcrusher_downsample_holds_samples() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();
    node.set_parameter("bits", DataValue::Control(16.0)); // High bits to isolate downsample effect
    node.set_parameter("downsample", DataValue::Control(8.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With downsample=8 and stereo, compare same-channel consecutive frames.
    // In interleaved stereo: [L0, R0, L1, R1, ...], stride=2 for same channel.
    let channels = 2;
    let mut repeated_count = 0;
    let mut total_compared = 0;
    for ch in 0..channels {
        for frame in 1..FRAMES {
            let curr_idx = frame * channels + ch;
            let prev_idx = (frame - 1) * channels + ch;
            if curr_idx < out_data.len()
                && prev_idx < out_data.len()
                && out_data[curr_idx].abs() > 0.01
            {
                total_compared += 1;
                if (out_data[curr_idx] - out_data[prev_idx]).abs() < 1e-6 {
                    repeated_count += 1;
                }
            }
        }
    }

    // With downsample=8, ~7/8 of samples should be held (same as previous)
    assert!(
        repeated_count > total_compared / 4,
        "Downsample should hold samples, repeated_count={repeated_count}/{total_compared}"
    );
}

/// Lower bit depth should produce more distortion than higher bit depth.
#[test]
fn test_bitcrusher_lower_bits_more_distortion() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_and_measure_diff = |harness: &mut TestHarness, bits: f32| -> f32 {
        let mut node = BitcrusherNode::default();
        node.set_parameter("bits", DataValue::Control(bits));
        node.set_parameter("downsample", DataValue::Control(1.0));
        node.set_parameter("mix", DataValue::Control(1.0));

        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        signal
            .iter()
            .zip(out_data.iter())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / signal.len() as f32
    };

    let diff_high_bits = process_and_measure_diff(&mut harness, 16.0);
    let diff_low_bits = process_and_measure_diff(&mut harness, 2.0);

    assert!(
        diff_low_bits > diff_high_bits,
        "Lower bit depth should cause more distortion: low_bits_diff={diff_low_bits}, high_bits_diff={diff_high_bits}"
    );
}

/// High bit depth should be near-transparent.
#[test]
fn test_bitcrusher_high_bits_near_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();
    node.set_parameter("bits", DataValue::Control(24.0));
    node.set_parameter("downsample", DataValue::Control(1.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let audio_in = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let max_diff: f32 = signal
        .iter()
        .zip(out_data.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_diff < 0.01,
        "24-bit crush should be near-transparent, max diff={max_diff}"
    );
}

/// Mix=0 should produce dry passthrough.
#[test]
fn test_bitcrusher_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();
    node.set_parameter("bits", DataValue::Control(2.0));
    node.set_parameter("downsample", DataValue::Control(8.0));
    node.set_parameter("mix", DataValue::Control(0.0));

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

/// Silent input should produce silent output.
#[test]
fn test_bitcrusher_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();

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
fn test_bitcrusher_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = BitcrusherNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}
