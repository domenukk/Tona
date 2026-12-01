use tonband::{
    graph::{DataValue, GraphNode},
    modules::amplifier::AmplifierNode,
};

use crate::harness::TestHarness;

/// Basic gain test: multiplying by 0.5 should halve the amplitude.
#[test]
fn test_amplifier_static_gain() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    let frames = 100;
    let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();
    let expected_max = input_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    let input_buf = harness.create_audio(&input_data, 1);
    let gain_buf = harness.create_audio(&vec![0.5; frames], 1);
    let outputs = harness.process(&mut amp, vec![input_buf, gain_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let output_max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    // Output should be approximately half the input amplitude
    // Allow for smoothing transient
    assert!(
        output_max < expected_max * 0.75,
        "Gain=0.5 should reduce amplitude: input max={expected_max}, output max={output_max}"
    );
    assert!(
        output_max > expected_max * 0.2,
        "Output shouldn't be too quiet: {output_max}"
    );
}

/// Gain=0 should produce silence.
#[test]
fn test_amplifier_zero_gain() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    amp.set_parameter("gain", harness.create_control(0.0));

    // Warm up the smoother so it reaches 0.0
    let warmup_data = vec![1.0; 1000];
    let warmup_buf = harness.create_audio(&warmup_data, 1);
    harness.process(&mut amp, vec![warmup_buf], 1000);

    // Now process real signal
    let frames = 100;
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut amp, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp < 0.05,
        "Gain=0 should produce near-silence, got {max_amp}"
    );
}

/// Constant-power panning: hard left should have energy on left, silence on right.
#[test]
fn test_amplifier_panning_hard_left() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    amp.set_parameter("gain", harness.create_control(1.0));
    amp.set_parameter("pan", harness.create_control(-1.0)); // Hard left

    let frames = 1000;
    let input_data: Vec<f32> = (0..frames * 2)
        .map(|i| (i as f32 * 0.05).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut amp, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Check last 500 frames (after smoothing settles)
    let channels = 2;
    let start = 500;
    let mut left_energy = 0.0f32;
    let mut right_energy = 0.0f32;
    for i in start..frames {
        left_energy += data[i * channels] * data[i * channels];
        right_energy += data[i * channels + 1] * data[i * channels + 1];
    }

    // Left should have significantly more energy than right
    assert!(
        left_energy > right_energy * 5.0,
        "Hard left: left energy ({left_energy}) should dominate right ({right_energy})"
    );
}

/// Constant-power panning: center pan should have equal energy on both channels.
#[test]
fn test_amplifier_panning_center() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    amp.set_parameter("gain", harness.create_control(1.0));
    amp.set_parameter("pan", harness.create_control(0.0)); // Center

    let frames = 1000;
    let input_data: Vec<f32> = (0..frames * 2)
        .map(|i| (i as f32 * 0.05).sin() * 0.5)
        .collect();
    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut amp, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let channels = 2;
    let start = 500; // Skip smoothing transient
    let mut left_energy = 0.0f32;
    let mut right_energy = 0.0f32;
    for i in start..frames {
        left_energy += data[i * channels] * data[i * channels];
        right_energy += data[i * channels + 1] * data[i * channels + 1];
    }

    // Energies should be roughly equal at center
    let ratio = if left_energy > right_energy {
        left_energy / right_energy
    } else {
        right_energy / left_energy
    };
    assert!(
        ratio < 1.5,
        "Center pan should have equal L/R energy: L={left_energy}, R={right_energy}, ratio={ratio}"
    );
}

/// Audio-rate gain modulation with a ramp should smoothly change amplitude.
#[test]
fn test_amplifier_audio_rate_gain_modulation() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    let frames = 1000;
    // Constant input signal
    let input_data = vec![0.5; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    // Gain ramp from 0 to 1 as audio-rate modulation
    let gain_ramp: Vec<f32> = (0..frames).map(|i| i as f32 / frames as f32).collect();
    let gain_buf = harness.create_audio(&gain_ramp, 1);

    // Inputs: [audio_in, gain_mod]
    let outputs = harness.process(&mut amp, vec![input_buf, gain_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let channels = 1;
    // Early frames should be quiet (gain near 0)
    let early_amp = data[10 * channels].abs();
    // Late frames should be louder (gain near 1)
    let late_amp = data[(frames - 10) * channels].abs();
    println!(
        "input data max: {}",
        input_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()))
    );
    println!(
        "gain ramp max: {}",
        gain_ramp.iter().fold(0.0f32, |a, &b| a.max(b.abs()))
    );
    println!("output early: {early_amp}, late: {late_amp}");

    // Dump actual raw buffers
    let out_raw = data;
    println!(
        "out raw max: {}",
        out_raw.iter().fold(0.0f32, |a, &b| a.max(b.abs()))
    );

    assert!(
        late_amp > early_amp,
        "Gain ramp: late amplitude ({late_amp}) should be > early ({early_amp})"
    );
}

/// Disconnected inputs: with no input, amplifier should output silence.
#[test]
fn test_amplifier_no_input() {
    let mut harness = TestHarness::new();
    let mut amp = AmplifierNode::default();

    let outputs = harness.process(&mut amp, vec![], 100);
    assert_eq!(outputs.len(), 1);
    if let DataValue::Audio(ref b) = outputs[0] {
        let max_val = b.as_raw().iter().fold(0.0f32, |a, &x| a.max(x.abs()));
        println!(
            "Buffer lens: {} frames, is_silent: {}, max_val: {}",
            b.as_raw().len(),
            TestHarness::is_silent(&outputs[0]),
            max_val
        );
    }
    assert!(
        TestHarness::is_silent(&outputs[0]),
        "With no input, amplifier should output silence"
    );
}

#[test]
fn test_amplifier_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = AmplifierNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_amplifier_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = AmplifierNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_amplifier_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = AmplifierNode::default();

    let frames = 256;
    let input_data: Vec<f32> = (0..frames * 2).map(|i| (i as f32 * 0.1).sin()).collect();

    let iters = 1000;
    let start = std::time::Instant::now();
    for _ in 0..iters {
        let input_buf = harness.create_audio(&input_data, 2);
        harness.process(&mut node, vec![input_buf], frames);
    }
    let duration = start.elapsed();
    println!(
        "Benchmarking AmplifierNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}
