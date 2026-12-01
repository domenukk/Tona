use tonband::{
    graph::{DataValue, GraphNode},
    modules::shimmer::ShimmerNode,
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

/// Shimmer reverb should produce non-silent output when fed audio.
#[test]
fn test_shimmer_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));

    // Warm up reverb buffers
    for _ in 0..20 {
        let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
        harness.process(&mut node, vec![audio_in], FRAMES);
    }

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Shimmer reverb should modify the signal compared to dry input.
#[test]
fn test_shimmer_modifies_signal() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));
    node.set_parameter("shimmer", DataValue::Control(0.8));
    node.set_parameter("size", DataValue::Control(0.7));

    // Warm up
    for _ in 0..20 {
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
        "Shimmer with non-zero settings should modify signal, avg diff={diff}"
    );
}

/// Shimmer amount parameter should affect the output: more shimmer = more pitched feedback.
#[test]
fn test_shimmer_amount_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let big_frames = 4096;

    let process_with_shimmer = |harness: &mut TestHarness, shimmer_amt: f32| -> Vec<f32> {
        let mut node = ShimmerNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("shimmer", DataValue::Control(shimmer_amt));
        node.set_parameter("size", DataValue::Control(0.9));

        // Extended warmup to let feedback network build up
        for _ in 0..50 {
            let signal = make_stereo_sine(big_frames);
            let audio_in = harness.create_audio(&signal, 2);
            harness.process(&mut node, vec![audio_in], big_frames);
        }

        let signal = make_stereo_sine(big_frames);
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], big_frames);
        TestHarness::get_audio_data(&outputs[0])
    };

    let out_no_shimmer = process_with_shimmer(&mut harness, 0.0);
    let out_full_shimmer = process_with_shimmer(&mut harness, 1.0);

    let diff: f32 = out_no_shimmer
        .iter()
        .zip(out_full_shimmer.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / out_no_shimmer.len() as f32;
    assert!(
        diff > 0.0001,
        "Different shimmer amounts should produce different outputs, avg diff={diff}"
    );
}

/// Larger size should produce a longer reverb tail.
#[test]
fn test_shimmer_size_affects_tail_length() {
    let mut harness = TestHarness::new().with_channels(2);

    let measure_tail_energy = |harness: &mut TestHarness, size: f32| -> f32 {
        let mut node = ShimmerNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("shimmer", DataValue::Control(0.3));
        node.set_parameter("size", DataValue::Control(size));

        // Feed impulse then silence
        let impulse_frames = 4096;
        let mut impulse_data = vec![0.0f32; impulse_frames * 2];
        impulse_data[0] = 1.0;
        impulse_data[1] = 1.0;
        let audio_in = harness.create_audio(&impulse_data, 2);
        harness.process(&mut node, vec![audio_in], impulse_frames);

        // Process more silence and measure tail
        let tail_frames = 4096;
        let silent = vec![0.0f32; tail_frames * 2];
        let audio_in = harness.create_audio(&silent, 2);
        let outputs = harness.process(&mut node, vec![audio_in], tail_frames);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        out_data.iter().map(|x| x * x).sum::<f32>() / out_data.len() as f32
    };

    let energy_small = measure_tail_energy(&mut harness, 0.2);
    let energy_large = measure_tail_energy(&mut harness, 0.9);

    assert!(
        energy_large > energy_small,
        "Larger size should produce more tail energy: small={energy_small}, large={energy_large}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_shimmer_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();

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
fn test_shimmer_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}

/// Mix=0 should produce dry passthrough.
#[test]
fn test_shimmer_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();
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

/// Output should remain finite after processing many blocks.
#[test]
fn test_shimmer_numerical_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();
    node.set_parameter("mix", DataValue::Control(0.8));
    node.set_parameter("shimmer", DataValue::Control(0.9));
    node.set_parameter("size", DataValue::Control(0.95));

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

/// Output amplitude should stay bounded even with extreme settings.
#[test]
fn test_shimmer_output_bounded() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = ShimmerNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("shimmer", DataValue::Control(1.0));
    node.set_parameter("size", DataValue::Control(0.999));

    for _ in 0..30 {
        let signal = make_stereo_sine(FRAMES);
        let audio_in = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &out_data {
            assert!(s.is_finite(), "Output must be finite, got {s}");
            assert!(
                s.abs() < 100.0,
                "Output should be reasonably bounded, got {s}"
            );
        }
    }
}
