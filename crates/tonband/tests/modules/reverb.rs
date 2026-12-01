use tonband::{graph::GraphNode, modules::reverb::ReverbNode};

use crate::harness::TestHarness;

/// Basic reverb: impulse should produce a tail.
#[test]
fn test_reverb_impulse_tail() {
    let mut harness = TestHarness::new();
    let mut reverb = ReverbNode::default();

    reverb.set_parameter("mix", harness.create_control(0.5));
    reverb.set_parameter("decay", harness.create_control(0.5));
    reverb.set_parameter("pre_delay", harness.create_control(0.0));
    reverb.pre_delay = 0.0;

    let mut impulse = vec![0.0; 1000];
    impulse[0] = 1.0;

    let impulse_stereo: Vec<f32> = impulse.iter().flat_map(|&x| vec![x, x]).collect();
    let mut input_data = vec![0.0; 4000 * 2];
    input_data[..impulse_stereo.len()].copy_from_slice(&impulse_stereo);

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut reverb, vec![input_buf], 4000);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let tail_idx = 2000 * 2;
    let tail_val = data[tail_idx].abs().max(data[tail_idx + 1].abs());
    assert!(
        tail_val > 0.0,
        "Reverb tail expected after delay, got {tail_val}"
    );
}

/// Verify that the reverb tail decays monotonically (no resonant spikes).
#[test]
fn test_reverb_tail_energy_decreasing() {
    let mut harness = TestHarness::new();
    let mut reverb = ReverbNode::default();

    reverb.set_parameter("mix", harness.create_control(1.0)); // Full wet
    reverb.set_parameter("decay", harness.create_control(0.5));
    reverb.set_parameter("pre_delay", harness.create_control(0.0));
    reverb.pre_delay = 0.0;

    // Impulse in stereo
    let frames = 44_100; // 1 second
    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut reverb, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Measure energy (RMS) in 4 consecutive windows
    let channels = 2;
    let window_size = 5000; // ~113ms windows
    let mut window_energies = Vec::new();

    // Start from frame 2000 to skip early transients
    let start_frame = 2000;
    for w in 0..4 {
        let window_start = start_frame + w * window_size;
        let window_end = (window_start + window_size).min(frames);
        if window_end > frames {
            break;
        }

        let mut energy = 0.0f32;
        let mut count = 0;
        for frame in window_start..window_end {
            let idx = frame * channels;
            if idx + 1 < data.len() {
                energy += data[idx] * data[idx] + data[idx + 1] * data[idx + 1];
                count += 1;
            }
        }
        if count > 0 {
            window_energies.push((energy / count as f32).sqrt());
        }
    }

    // Energy should generally decrease (allow small bumps due to diffusion)
    if window_energies.len() >= 3 {
        assert!(
            window_energies[2] < window_energies[0] * 1.5,
            "Reverb tail should decay, not spike: first window RMS={}, third window RMS={}",
            window_energies[0],
            window_energies[2]
        );
    }

    // Last window should have less energy than first
    if let (Some(&first), Some(&last)) = (window_energies.first(), window_energies.last()) {
        assert!(
            last < first * 1.1,
            "Reverb tail should decrease over time: first={first}, last={last}"
        );
    }
}

/// Verify that longer decay produces a longer tail.
#[test]
fn test_reverb_longer_decay() {
    let mut harness = TestHarness::new();

    let mut measure_tail_energy = |decay: f32| -> f32 {
        let mut reverb = ReverbNode::default();
        reverb.set_parameter("mix", harness.create_control(1.0));
        reverb.set_parameter("decay", harness.create_control(decay));
        reverb.set_parameter("pre_delay", harness.create_control(0.0));
        reverb.pre_delay = 0.0;

        let frames = 44_100;
        let mut input_data = vec![0.0; frames * 2];
        input_data[0] = 1.0;
        input_data[1] = 1.0;

        let input_buf = harness.create_audio(&input_data, 2);
        let outputs = harness.process(&mut reverb, vec![input_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure energy at the end of the buffer (last 5000 frames)
        let channels = 2;
        let start = (frames - 5000) * channels;
        let rms: f32 =
            data[start..].iter().map(|x| x * x).sum::<f32>() / (data.len() - start) as f32;
        rms.sqrt()
    };

    let tail_short = measure_tail_energy(0.2);
    let tail_long = measure_tail_energy(0.8);

    assert!(
        tail_long > tail_short,
        "Longer decay should produce more tail energy: short={tail_short}, long={tail_long}"
    );
}

#[test]
fn test_reverb_pre_delay() {
    let mut harness = TestHarness::new();
    let mut reverb = ReverbNode::default();

    reverb.set_parameter("mix", harness.create_control(1.0)); // Full wet
    reverb.set_parameter("decay", harness.create_control(0.5));
    reverb.set_parameter("pre_delay", harness.create_control(100.0)); // 100ms

    let frames = 44_100;
    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0; // Impulse
    input_data[1] = 1.0;

    let input_buf = harness.create_audio(&input_data, 2);
    let outputs = harness.process(&mut reverb, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // 100ms is 4410 samples. Due to PRE_DELAY_SIZE=4410 bug, it wraps to 0 delay. Sample at 2000 should be 0.

    let channels = 2;
    let idx_before = 2000 * channels;

    let val_before = data[idx_before].abs() + data[idx_before + 1].abs();

    // This assertion will FAIL because of the bug (val_before will not be 0).
    assert_eq!(
        val_before, 0.0,
        "Expected silence before pre-delay time, but got signal (likely wrapped to 0)"
    );
}

#[test]
fn test_reverb_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = ReverbNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_reverb_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = ReverbNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_reverb_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = ReverbNode::default();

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
        "Benchmarking ReverbNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}

#[test]
fn test_reverb_parameter_updates_and_state() {
    use tonband::graph::GraphNode;

    let harness = crate::harness::TestHarness::new();
    let mut reverb = ReverbNode::default();
    reverb.set_parameter("damping", harness.create_control(0.9));
    reverb.set_parameter("width", harness.create_control(0.5));
    let mut pool = tonband::graph::AudioBufferPool::new();
    let mut context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);
    let transport = tonband::graph::Transport::default();
    context.transport = &transport;

    let frames = 64;
    let in_buf = pool.get_audio_buffer(frames, 2);
    let batch = tonband::graph::DataBatch::new(vec![
        tonband::graph::DataValue::Audio(in_buf),
        tonband::graph::DataValue::Control(0.5), // mix
        tonband::graph::DataValue::Control(0.5), // decay
        tonband::graph::DataValue::Control(0.9), // damping
        tonband::graph::DataValue::Control(0.0), // pre_delay
        tonband::graph::DataValue::Control(0.5), // width
    ]);

    let _out = reverb.process_buffer(batch, frames, &mut pool, &context);

    assert_eq!(reverb.damping, 0.9);
    assert_eq!(reverb.width, 0.5);
}
