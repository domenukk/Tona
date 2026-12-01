use tonband::{
    graph::{DataValue, GraphNode},
    modules::ping_pong_delay::PingPongDelayNode,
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

/// Ping-pong delay should produce non-silent output.
#[test]
fn test_ping_pong_delay_passes_audio() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.5));

    // Warm up delay buffers
    for _ in 0..5 {
        let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
        harness.process(&mut node, vec![audio_in], FRAMES);
    }

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    assert!(!TestHarness::is_silent(&outputs[0]));
}

/// Ping-pong delay should create stereo separation: L and R channels should differ.
#[test]
fn test_ping_pong_delay_creates_stereo_separation() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));
    node.set_parameter("time", DataValue::Control(0.01));
    node.set_parameter("feedback", DataValue::Control(0.5));

    // Warm up
    for _ in 0..10 {
        let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
        harness.process(&mut node, vec![audio_in], FRAMES);
    }

    let audio_in = harness.create_audio(&make_stereo_sine(FRAMES), 2);
    let outputs = harness.process(&mut node, vec![audio_in], FRAMES);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Extract L and R channels and compare
    let mut lr_diff_sum = 0.0f32;
    let mut count = 0;
    for i in (0..out_data.len()).step_by(2) {
        if i + 1 < out_data.len() {
            lr_diff_sum += (out_data[i] - out_data[i + 1]).abs();
            count += 1;
        }
    }
    let avg_lr_diff = if count > 0 {
        lr_diff_sum / count as f32
    } else {
        0.0
    };

    assert!(
        avg_lr_diff > 0.001,
        "Ping-pong delay should create L/R difference, avg diff={avg_lr_diff}"
    );
}

/// Feedback should produce decaying echoes in the ping-pong delay.
#[test]
fn test_ping_pong_delay_feedback_produces_echoes() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();

    let delay_time = 0.01; // 10ms
    node.set_parameter("time", DataValue::Control(delay_time));
    node.set_parameter("feedback", DataValue::Control(0.7));
    node.set_parameter("mix", DataValue::Control(1.0));

    // Feed impulse then silence
    let impulse_frames = 4096;
    let mut impulse_data = vec![0.0f32; impulse_frames * 2];
    impulse_data[0] = 1.0; // L
    impulse_data[1] = 1.0; // R

    let audio_in = harness.create_audio(&impulse_data, 2);
    let outputs = harness.process(&mut node, vec![audio_in], impulse_frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Measure energy in early and late portions
    let channels = 2;
    let delay_samples = (delay_time * SAMPLE_RATE) as usize;

    // Energy right after first echo
    let early_start = delay_samples * channels;
    let early_end = (delay_samples * 2).min(impulse_frames) * channels;
    let early_energy: f32 = out_data[early_start..early_end.min(out_data.len())]
        .iter()
        .map(|x| x * x)
        .sum();

    // Energy after several echoes
    let late_start = (delay_samples * 6).min(impulse_frames) * channels;
    let late_end = (delay_samples * 8).min(impulse_frames) * channels;
    let late_energy: f32 = out_data[late_start..late_end.min(out_data.len())]
        .iter()
        .map(|x| x * x)
        .sum();

    // Early echoes should be louder than late echoes (decay)
    assert!(
        early_energy > late_energy,
        "Echoes should decay: early_energy={early_energy}, late_energy={late_energy}"
    );
    assert!(
        early_energy > 0.0,
        "There should be audible echoes, early_energy={early_energy}"
    );
}

/// Silent input should produce near-silent output.
#[test]
fn test_ping_pong_delay_silent_input() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();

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
fn test_ping_pong_delay_zero_frames() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();

    let audio_in = harness.create_audio(&[], 2);
    let outputs = harness.process(&mut node, vec![audio_in], 0);
    assert_eq!(outputs.len(), 1);
}

/// Mix=0 should produce dry passthrough.
#[test]
fn test_ping_pong_delay_dry_mix_passthrough() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.0));

    // Warm up so the parameter smoother converges from default 0.5 to 0.0
    for _ in 0..10 {
        let warmup = make_stereo_sine(FRAMES);
        let audio_in = harness.create_audio(&warmup, 2);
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
        .sum::<f32>();
    assert!(
        diff < 1.0,
        "Mix=0 should pass through unchanged, total diff={diff}"
    );
}

/// Delay time parameter should affect the output.
#[test]
fn test_ping_pong_delay_time_affects_output() {
    let mut harness = TestHarness::new().with_channels(2);
    let signal = make_stereo_sine(FRAMES);

    let process_with_time = |harness: &mut TestHarness, time: f32| -> Vec<f32> {
        let mut node = PingPongDelayNode::default();
        node.set_parameter("mix", DataValue::Control(1.0));
        node.set_parameter("time", DataValue::Control(time));
        node.set_parameter("feedback", DataValue::Control(0.5));

        for _ in 0..10 {
            let audio_in = harness.create_audio(&signal, 2);
            harness.process(&mut node, vec![audio_in], FRAMES);
        }

        let audio_in = harness.create_audio(&signal, 2);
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

/// Output should remain finite after processing many blocks.
#[test]
fn test_ping_pong_delay_numerical_stability() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();
    node.set_parameter("mix", DataValue::Control(0.8));
    node.set_parameter("feedback", DataValue::Control(0.9));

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

/// Feedback=0 should produce only a single echo, no repeated bouncing.
#[test]
fn test_ping_pong_delay_no_feedback_single_echo() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = PingPongDelayNode::default();

    let delay_time = 0.02; // 20ms
    node.set_parameter("time", DataValue::Control(delay_time));
    node.set_parameter("feedback", DataValue::Control(0.0));
    node.set_parameter("mix", DataValue::Control(1.0));

    let frames = 8192;
    let mut impulse_data = vec![0.0f32; frames * 2];
    impulse_data[0] = 1.0;
    impulse_data[1] = 1.0;

    let audio_in = harness.create_audio(&impulse_data, 2);
    let outputs = harness.process(&mut node, vec![audio_in], frames);
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let delay_samples = (delay_time * SAMPLE_RATE) as usize;
    let channels = 2;

    // Third echo position should be silent with zero feedback
    let third_echo = delay_samples * 3;
    if third_echo < frames {
        let mut third_peak = 0.0f32;
        for offset in -3..=3_isize {
            let frame = (third_echo as isize + offset) as usize;
            if frame < frames {
                let idx = frame * channels;
                if idx + 1 < out_data.len() {
                    third_peak = third_peak
                        .max(out_data[idx].abs())
                        .max(out_data[idx + 1].abs());
                }
            }
        }
        assert!(
            third_peak < 0.01,
            "With 0 feedback, third echo should be silent, got {third_peak}"
        );
    }
}
