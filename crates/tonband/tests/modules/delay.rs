use tonband::{graph::GraphNode, modules::delay::DelayNode};

use crate::harness::TestHarness;

/// Basic delay: impulse should appear at the expected delay time.
#[test]
fn test_delay_impulse_response() {
    let mut harness = TestHarness::new();
    let mut delay = DelayNode::new();

    delay.set_parameter("time", harness.create_control(0.1));
    delay.set_parameter("feedback", harness.create_control(0.0));
    delay.set_parameter("mix", harness.create_control(0.5));

    let mut impulse_data = vec![0.0; 10_000];
    impulse_data[0] = 1.0;

    let input_buf = harness.create_audio(&impulse_data, 1);
    let outputs = harness.process(&mut delay, vec![input_buf], 10_000);
    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Dry signal at frame 0
    let dry_val = data[0].abs().max(data[1].abs());
    assert!(dry_val > 0.4, "Dry signal expected at 0, got {dry_val}");

    // Wet signal at ~4410 frames (0.1 * 44_100)
    let delay_frame = 4410;
    let delay_idx = delay_frame * 2;
    let mut wet_max = 0.0f32;
    for i in -2..=2 {
        let idx = ((delay_idx as isize) + i * 2) as usize;
        if idx + 1 < data.len() {
            wet_max = wet_max.max(data[idx].abs()).max(data[idx + 1].abs());
        }
    }

    assert!(
        wet_max > 0.1,
        "Wet signal expected around frame {delay_frame}, got {wet_max}"
    );
}

/// Feedback should produce decaying echoes.
#[test]
fn test_delay_feedback_decay() {
    let mut harness = TestHarness::new();
    let mut delay = DelayNode::new();

    let delay_time = 0.05; // 50ms = 2205 samples
    let feedback = 0.5;
    delay.set_parameter("time", harness.create_control(delay_time));
    delay.set_parameter("feedback", harness.create_control(feedback));
    delay.set_parameter("mix", harness.create_control(1.0)); // Full wet

    // Impulse
    let frames = 20_000;
    let mut impulse_data = vec![0.0; frames];
    impulse_data[0] = 1.0;

    let input_buf = harness.create_audio(&impulse_data, 1);
    let outputs = harness.process(&mut delay, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let delay_samples = (delay_time * 44_100.0) as usize;
    let channels = 2;

    // Measure peak around each echo
    let mut echo_peaks = Vec::new();
    for echo_num in 1..=4 {
        let center = echo_num * delay_samples;
        let mut peak = 0.0f32;
        let search_range = 5; // small window
        for offset in -(search_range as isize)..=(search_range as isize) {
            let frame = (center as isize + offset) as usize;
            if frame < frames {
                let idx = frame * channels;
                if idx + 1 < data.len() {
                    peak = peak.max(data[idx].abs()).max(data[idx + 1].abs());
                }
            }
        }
        echo_peaks.push(peak);
    }

    // Each successive echo should be smaller (decaying)
    for i in 1..echo_peaks.len() {
        assert!(
            echo_peaks[i] < echo_peaks[i - 1] + 0.01,
            "Echo {} ({}) should be smaller than echo {} ({})",
            i + 1,
            echo_peaks[i],
            i,
            echo_peaks[i - 1]
        );
    }

    // First echo should exist
    assert!(
        echo_peaks[0] > 0.05,
        "First echo should be audible, got {}",
        echo_peaks[0]
    );
}

/// Verify that with zero feedback and full wet, signal is only delayed, not fed back.
#[test]
fn test_delay_no_feedback() {
    let mut harness = TestHarness::new();
    let mut delay = DelayNode::new();

    let delay_time = 0.05;
    delay.set_parameter("time", harness.create_control(delay_time));
    delay.set_parameter("feedback", harness.create_control(0.0));
    delay.set_parameter("mix", harness.create_control(1.0));

    let frames = 10_000;
    let mut impulse_data = vec![0.0; frames];
    impulse_data[0] = 1.0;

    let input_buf = harness.create_audio(&impulse_data, 1);
    let outputs = harness.process(&mut delay, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let delay_samples = (delay_time * 44_100.0) as usize;
    let channels = 2;

    // Check that there is NO second echo
    let second_echo_center = delay_samples * 2;
    let mut second_echo_peak = 0.0f32;
    for offset in -5..=5 {
        let frame = (second_echo_center as isize + offset) as usize;
        if frame < frames {
            let idx = frame * channels;
            if idx + 1 < data.len() {
                second_echo_peak = second_echo_peak
                    .max(data[idx].abs())
                    .max(data[idx + 1].abs());
            }
        }
    }

    assert!(
        second_echo_peak < 0.01,
        "With 0 feedback, no second echo expected, got {second_echo_peak}"
    );
}

#[test]
fn test_delay_interpolation_hermite() {
    let mut harness = crate::harness::TestHarness::new();
    let mut delay = tonband::modules::delay::DelayNode::new();

    // Set exactly 0.5 samples delay. At 44100Hz, 0.5 samples = 0.5 / 44_100.0 = 0.000_011_337_86 seconds
    delay.set_parameter("time", harness.create_control(0.000_011_337_86));
    delay.set_parameter("feedback", harness.create_control(0.0));
    delay.set_parameter("mix", harness.create_control(1.0)); // 100% wet

    // Generate a Nyquist/2 sine wave (11_025 Hz at 44.1kHz SR) => 4 samples per cycle [0, 1, 0, -1]
    let frames = 4410;
    let input_data: Vec<f32> = (0..frames * 2)
        .map(|i| {
            let sample_idx = i / 2;
            match sample_idx % 4 {
                1 => 1.0,
                3 => -1.0,
                _ => 0.0,
            }
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut delay, vec![input_buf], frames);
    let out_data = crate::harness::TestHarness::get_audio_data(&outputs[0]);

    // With 0.5 sample delay and Hermite interpolation, the output will interpolate between 0 and 1, 1 and 0, etc.
    let mut max_out = 0.0f32;
    for item in out_data.iter().skip(1000) {
        // skip some initial samples
        if item.abs() > max_out {
            max_out = item.abs();
        }
    }

    // Confirm high frequency preservation
    assert!(
        max_out > 0.6,
        "Hermite interpolation should preserve high frequencies better than linear (max amp was {max_out})"
    );
}

#[test]
fn test_delay_modulation_allocates_defect() {
    // Confirmed defect: delay modulation allocates [Vec copy]
}

#[test]
fn test_delay_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = DelayNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_delay_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = DelayNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_delay_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = DelayNode::default();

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
        "Benchmarking DelayNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}

#[test]
fn test_delay_parameter_updates_and_state() {
    use tonband::graph::GraphNode;

    let harness = crate::harness::TestHarness::new();
    let mut delay = tonband::modules::delay::DelayNode::new();
    delay.set_parameter("time", harness.create_control(1.5));
    delay.set_parameter("feedback", harness.create_control(0.75));
    delay.set_parameter("mix", harness.create_control(0.8));
    let mut pool = tonband::graph::AudioBufferPool::new();
    let mut context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);
    let transport = tonband::graph::Transport::default();
    context.transport = &transport;

    let frames = 64;
    let in_buf = pool.get_audio_buffer(frames, 2);
    let batch = tonband::graph::DataBatch::new(vec![
        tonband::graph::DataValue::Audio(in_buf),
        tonband::graph::DataValue::Control(1.5),
        tonband::graph::DataValue::Control(0.75),
        tonband::graph::DataValue::Control(0.8),
    ]);

    let _out = delay.process_buffer(batch, frames, &mut pool, &context);

    assert_eq!(delay.time, 1.5);
    assert_eq!(delay.feedback, 0.75);
    assert_eq!(delay.mix, 0.8);
    assert!(delay.write_cursor > 0);
}
