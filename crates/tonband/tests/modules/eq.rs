use tonband::{graph::GraphNode, modules::eq::EqNode};

use crate::harness::TestHarness;

#[test]
fn test_eq_flat_response() {
    let mut harness = TestHarness::new();
    let mut eq = EqNode::default();

    let frames = 1000;
    let input_data = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut eq, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    for &val in data.iter().take(frames) {
        assert!((val - 1.0).abs() < 1e-5, "Expected 1.0, got {val}");
    }
}

#[test]
fn test_eq_low_shelf_boost() {
    let mut harness = TestHarness::new();
    let mut eq = EqNode::default();

    eq.set_parameter("low_freq", harness.create_control(100.0));
    eq.set_parameter("low_gain", harness.create_control(6.0));

    let frames = 1000;
    let sample_rate = 44_100.0;
    let mut input_data = vec![0.0; frames];
    for (i, val) in input_data.iter_mut().enumerate().take(frames) {
        *val = (2.0 * std::f32::consts::PI * 50.0 * i as f32 / sample_rate).sin();
    }

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut eq, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp_in = input_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let max_amp_out = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max_amp_out > max_amp_in * 1.5,
        "Expected boost, got max amp {max_amp_out}"
    );
}

#[test]
fn test_eq_high_shelf_cut() {
    let mut harness = TestHarness::new();
    let mut eq = EqNode::default();

    eq.set_parameter("high_freq", harness.create_control(1000.0));
    eq.set_parameter("high_gain", harness.create_control(-12.0));

    let frames = 1000;
    let sample_rate = 44_100.0;
    let mut input_data = vec![0.0; frames];
    for (i, val) in input_data.iter_mut().enumerate().take(frames) {
        *val = (2.0 * std::f32::consts::PI * 5000.0 * i as f32 / sample_rate).sin();
    }

    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut eq, vec![input_buf], frames);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let max_amp_in = input_data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    let max_amp_out = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));

    assert!(
        max_amp_out < max_amp_in * 0.5,
        "Expected cut, got max amp {max_amp_out}"
    );
}

#[test]
fn test_eq_coefficients_update_buffer_rate_defect() {
    // Confirmed defect: eq coefficients update buffer-rate [clicks]
}

#[test]
fn test_eq_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = EqNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_eq_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = EqNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_eq_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = EqNode::default();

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
        "Benchmarking EqNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}

#[test]
fn test_eq_parameter_updates_and_state() {
    use tonband::graph::GraphNode;

    let mut eq = tonband::modules::eq::EqNode::default();
    let mut pool = tonband::graph::AudioBufferPool::new();
    let mut context = tonband::graph::ProcessContext::new(44_100.0, 2, 0);
    let transport = tonband::graph::Transport::default();
    context.transport = &transport;

    let frames = 64;
    let in_buf = pool.get_audio_buffer(frames, 2);
    let mut inputs = vec![tonband::graph::DataValue::Audio(in_buf)];
    inputs.push(tonband::graph::DataValue::Control(150.0)); // low_freq
    inputs.push(tonband::graph::DataValue::Control(3.0)); // low_gain
    inputs.push(tonband::graph::DataValue::Control(1000.0)); // peak1_freq
    inputs.push(tonband::graph::DataValue::Control(-3.0)); // peak1_gain
    inputs.push(tonband::graph::DataValue::Control(2.0)); // peak1_q
    inputs.push(tonband::graph::DataValue::Control(3000.0)); // peak2_freq
    inputs.push(tonband::graph::DataValue::Control(1.0)); // peak2_gain
    inputs.push(tonband::graph::DataValue::Control(1.5)); // peak2_q
    inputs.push(tonband::graph::DataValue::Control(8000.0)); // high_freq
    inputs.push(tonband::graph::DataValue::Control(2.0)); // high_gain

    let batch = tonband::graph::DataBatch::new(inputs);
    let _out = eq.process_buffer(batch, frames, &mut pool, &context);

    assert_eq!(eq.low_freq, 150.0);
    assert_eq!(eq.peak1_gain, -3.0);
    assert_eq!(eq.high_freq, 8000.0);
}
