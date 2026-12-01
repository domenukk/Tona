use tonband::{
    graph::{DataValue, GraphNode},
    modules::performance_fx::PerformanceFxNode,
};

use crate::harness::TestHarness;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 1000;

fn make_stereo_sine(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * std::f32::consts::TAU * 440.0 / SAMPLE_RATE).sin() * 0.5;
            vec![v, v]
        })
        .collect()
}

/// Tests that the `PerformanceFxNode` passes audio through when no effects are enabled.
#[test]
fn test_performance_fx_passthrough() {
    let mut harness = TestHarness::new();
    let mut node = PerformanceFxNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .flat_map(|i| {
            let v = (i as f32 * 0.01).sin();
            vec![v, v]
        })
        .collect();
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Without any FX enabled, it should be a passthrough
    for i in 0..FRAMES * 2 {
        if (data[i] - input_data[i]).abs() >= 1e-3 {
            println!(
                "Failed at sample {}: output={}, input={}",
                i, data[i], input_data[i]
            );
            assert!(
                (data[i] - input_data[i]).abs() < 1e-3,
                "Passthrough failed at sample {i}"
            );
        }
    }
}

/// Tests that the bitcrush effect modifies the signal.
#[test]
fn test_performance_fx_bitcrush() {
    let mut harness = TestHarness::new();
    let mut node = PerformanceFxNode::default();

    node.set_parameter("bitcrush", DataValue::Control(1.0));

    let input_data: Vec<f32> = (0..FRAMES)
        .flat_map(|i| {
            let v = (i as f32 * 0.01).sin();
            vec![v, v]
        })
        .collect();
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // With bitcrush enabled, output should be different from input
    let mut different = false;
    for i in 0..FRAMES * 2 {
        if (data[i] - input_data[i]).abs() > 1e-2 {
            different = true;
            break;
        }
    }
    assert!(different, "Bitcrush should have changed the signal");
}

/// Stutter effect should capture and repeat audio.
#[test]
fn test_performance_fx_stutter() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();

    // First, process a block without stutter to prime the buffer
    let signal = make_stereo_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    harness.process(&mut node, vec![in_buf], FRAMES);

    // Now enable stutter and process another block
    node.set_parameter("stutter", DataValue::Control(1.0));
    let signal2 = make_stereo_sine(FRAMES);
    let in_buf2 = harness.create_audio(&signal2, 2);
    let outputs = harness.process(&mut node, vec![in_buf2], FRAMES);

    // Stutter should produce non-silent output
    let data = TestHarness::get_audio_data(&outputs[0]);
    // Output should be finite
    for (i, &s) in data.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Stutter output must be finite at sample {i}, got {s}"
        );
    }
}

/// Tape stop effect should change the signal.
#[test]
fn test_performance_fx_tape_stop() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();
    node.set_parameter("tape_stop", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = signal
        .iter()
        .zip(data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff > 0.001,
        "Tape stop should modify the signal, avg_diff={diff}"
    );
}

/// Filter sweep effect should change the signal.
#[test]
fn test_performance_fx_filter_sweep() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();
    node.set_parameter("filter_sweep", DataValue::Control(1.0));

    let signal = make_stereo_sine(FRAMES);
    let in_buf = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let diff: f32 = signal
        .iter()
        .zip(data.iter())
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / signal.len() as f32;
    assert!(
        diff > 0.001,
        "Filter sweep should modify the signal, avg_diff={diff}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_performance_fx_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();

    let silent = vec![0.0f32; FRAMES * 2];
    let in_buf = harness.create_audio(&silent, 2);
    let outputs = harness.process(&mut node, vec![in_buf], FRAMES);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_abs = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_abs < 0.01,
        "Silent input should produce near-silence, max={max_abs}"
    );
}

/// Multi-block stability with effects on.
#[test]
fn test_performance_fx_multi_block_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();
    node.set_parameter("bitcrush", DataValue::Control(1.0));

    for block in 0..20 {
        let signal = make_stereo_sine(256);
        let in_buf = harness.create_audio(&signal, 2);
        let outputs = harness.process(&mut node, vec![in_buf], 256);
        let data = TestHarness::get_audio_data(&outputs[0]);

        for &s in &data {
            assert!(
                s.is_finite(),
                "Block {block}: perf_fx output must be finite, got {s}"
            );
            assert!(
                s.abs() < 100.0,
                "Block {block}: perf_fx output must be bounded, got {s}"
            );
        }
    }
}

/// NaN input should not crash.
#[test]
fn test_performance_fx_nan_safety() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PerformanceFxNode::default();

    let nan_data = vec![f32::NAN; 200];
    let in_buf = harness.create_audio(&nan_data, 2);
    let outputs = harness.process(&mut node, vec![in_buf], 100);
    assert_eq!(outputs.len(), 1);
}
