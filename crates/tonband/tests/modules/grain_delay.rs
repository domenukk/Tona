use tonband::{
    graph::{DataValue, GraphNode},
    modules::grain_delay::GrainDelayNode,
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

/// Grain delay should produce non-silent output when fed audio.
#[test]
fn test_grain_delay_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));

    // Warm up delay buffer
    for _ in 0..5 {
        let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
        harness.process(&mut node, vec![audio_in], FRAMES);
    }

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// With non-zero mix, grain delay should modify the signal compared to dry.
#[test]
fn test_grain_delay_modifies_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));
    node.set_parameter("time", DataValue::Control(0.01));
    node.set_parameter("pitch", DataValue::Control(4.0));
    node.set_parameter("size", DataValue::Control(0.05));

    // Warm up
    for _ in 0..10 {
        let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
        harness.process(&mut node, vec![audio_in], FRAMES);
    }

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
        "Grain delay with pitch shift should modify signal, avg diff={diff}"
    );
}

/// Pitch shift parameter should change the output: different pitch values yield different results.
#[test]
fn test_grain_delay_pitch_affects_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    let process_with_pitch = |harness: &mut TestHarness, pitch: f32| -> Vec<f32> {
        let mut node = GrainDelayNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("time", DataValue::Control(0.01));
        node.set_parameter("pitch", DataValue::Control(pitch));
        node.set_parameter("size", DataValue::Control(0.05));

        // Warm up
        for _ in 0..10 {
            let audio_in = harness.create_audio(&signal, 1);
            harness.process(&mut node, vec![audio_in], FRAMES);
        }

        let audio_in = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_zero_pitch = process_with_pitch(&mut harness, 0.0);
    let out_high_pitch = process_with_pitch(&mut harness, 7.0);

    let diff: f32 = out_zero_pitch
        .iter()
        .zip(out_high_pitch.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_zero_pitch.len() as f32;
    assert!(
        diff > 0.001,
        "Different pitch values should produce different outputs, avg diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_grain_delay_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));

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

/// Zero frames should not panic.
#[test]
fn test_grain_delay_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}

/// Grain size parameter should influence the output character when pitch-shifting is active
/// (at `pitch = 0.0`, complementary Hann COLA intentionally cancels window modulation).
#[test]
fn test_grain_delay_grain_size_affects_output() {
    const GRAIN_SIZE_TEST_PITCH_ST: f32 = 4.0;
    let mut harness = TestHarness::new().with_channels(1);
    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    let process_with_grain_size = |harness: &mut TestHarness, grain_size: f32| -> Vec<f32> {
        let mut node = GrainDelayNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("time", DataValue::Control(0.01));
        node.set_parameter("pitch", DataValue::Control(GRAIN_SIZE_TEST_PITCH_ST));
        node.set_parameter("size", DataValue::Control(grain_size));

        for _ in 0..10 {
            let audio_in = harness.create_audio(&signal, 1);
            harness.process(&mut node, vec![audio_in], FRAMES);
        }

        let audio_in = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_small = process_with_grain_size(&mut harness, 0.01);
    let out_large = process_with_grain_size(&mut harness, 0.1);

    let diff: f32 = out_small
        .iter()
        .zip(out_large.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_small.len() as f32;
    assert!(
        diff > 0.001,
        "Different grain sizes should produce different outputs, avg diff={diff}"
    );
}

/// Output should remain finite after processing many blocks.
#[test]
fn test_grain_delay_numerical_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.8));
    node.set_parameter("pitch", DataValue::Control(5.0));

    for block in 0..20 {
        let signal = make_stereo_sine(FRAMES);
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(
                s.is_finite(),
                "Output must remain finite at block {block}, got {s}"
            );
        }
    }
}

/// Mix=0 should produce dry passthrough.
#[test]
fn test_grain_delay_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = GrainDelayNode::default();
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

/// Delay time parameter should affect where echoes appear.
#[test]
fn test_grain_delay_time_affects_output() {
    let mut harness = TestHarness::new().with_channels(1);
    let signal: Vec<f32> = (0..FRAMES)
        .map(|i| (i as f32 * std::f32::consts::TAU * TEST_FREQ / SAMPLE_RATE).sin())
        .collect();

    let process_with_time = |harness: &mut TestHarness, time: f32| -> Vec<f32> {
        let mut node = GrainDelayNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("time", DataValue::Control(time));

        for _ in 0..10 {
            let audio_in = harness.create_audio(&signal, 1);
            harness.process(&mut node, vec![audio_in], FRAMES);
        }

        let audio_in = harness.create_audio(&signal, 1);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_short = process_with_time(&mut harness, 0.01);
    let out_long = process_with_time(&mut harness, 0.5);

    let diff: f32 = out_short
        .iter()
        .zip(out_long.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_short.len() as f32;
    assert!(
        diff > 0.001,
        "Different delay times should produce different outputs, avg diff={diff}"
    );
}
