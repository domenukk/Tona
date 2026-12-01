use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::limiter::LimiterNode,
};

#[test]
fn test_limiter_clipping() {
    let mut node = LimiterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 1,
        ..Default::default()
    };

    let frames = 1024;
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    audio_in.fill(2.0); // Way above 0dB

    let mut inputs = DataBatch::new(Vec::new());
    inputs.push(DataValue::Audio(audio_in));

    // Set ceiling to -1dB
    node.set_parameter("ceiling", DataValue::Control(-1.0));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);
    let audio_out = output.get(0).unwrap().as_audio().unwrap();
    let raw = audio_out.as_raw();

    // Check if output is limited (with some margin for smoothing/lookahead)
    // -1dB is ~0.89
    for &sample in &raw[300..] {
        // skip initial attack and latency
        assert!(
            sample.abs() <= 1.0,
            "Limiter should keep output below 0dB. Got {sample}"
        );
    }
}

#[test]
fn test_limiter_latency() {
    const DEFAULT_LOOKAHEAD_MS: f32 = 5.0;
    const MS_TO_SEC: f32 = 0.001;
    const DEFAULT_SR_HZ: f32 = 44_100.0;
    const OVERSAMPLE_2X_PEAK_DELAY_SAMPLES: u32 = 4;

    let lookahead_samples = (DEFAULT_LOOKAHEAD_MS * MS_TO_SEC * DEFAULT_SR_HZ).round() as u32;

    let default_node = LimiterNode::default();
    assert_eq!(
        default_node.latency_samples(),
        lookahead_samples + OVERSAMPLE_2X_PEAK_DELAY_SAMPLES
    );

    let base_rate_node = LimiterNode {
        oversample: 0.0,
        ..LimiterNode::default()
    };
    assert_eq!(base_rate_node.latency_samples(), lookahead_samples);
}

#[test]
fn test_limiter_makeup_gain() {
    let mut node = LimiterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 1,
        ..Default::default()
    };

    let frames = 1024;
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    audio_in.fill(0.5); // Signal at -6dB

    let mut inputs = DataBatch::new(Vec::new());
    inputs.push(DataValue::Audio(audio_in));

    // Set ceiling to 0dB (1.0)
    node.set_parameter("ceiling", DataValue::Control(0.0));
    // Set makeup gain to 6dB (approx 2.0)
    node.set_parameter("makeup", DataValue::Control(6.0));
    // Set fast release for prompt settling within a single test block
    node.set_parameter("release", DataValue::Control(5.0));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);
    let audio_out = output.get(0).unwrap().as_audio().unwrap();
    let raw = audio_out.as_raw();

    // 6dB makeup gain should boost -6dB input to ~1.0 at the 0dB ceiling in steady state.
    // Tolerance: 0.1 (~0.9 dB) for lookahead smoothing and envelope settling.
    for (i, &sample) in raw.iter().enumerate().skip(300) {
        assert!(
            (sample.abs() - 1.0).abs() < 0.1,
            "Output should be around 1.0 with makeup gain. Index {i}: got {sample}"
        );
    }
}

#[test]
fn test_limiter_oversampling() {
    let mut node = LimiterNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        sample_rate: 44_100.0,
        channels: 1,
        ..Default::default()
    };

    let frames = 1024;
    let mut audio_in = pool.get_audio_buffer(frames, 1);
    let raw_in = audio_in.as_raw_mut();
    for (i, item) in raw_in.iter_mut().enumerate().take(frames) {
        *item = (i as f32 * 0.5).sin() * 0.99;
    }

    let mut inputs = DataBatch::new(Vec::new());
    inputs.push(DataValue::Audio(audio_in));

    node.set_parameter("oversample", DataValue::Control(1.0));
    node.set_parameter("ceiling", DataValue::Control(-0.1));

    let output = node.process_buffer(inputs, frames, &mut pool, &context);
    let audio_out = output.get(0).unwrap().as_audio().unwrap();
    let raw = audio_out.as_raw();

    for &sample in &raw[300..] {
        assert!(
            sample.abs() <= 1.0,
            "Oversampled limiter should keep output below 0dB. Got {sample}"
        );
    }
}

#[test]
fn test_limiter_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = LimiterNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_limiter_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = LimiterNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_limiter_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = LimiterNode::default();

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
        "Benchmarking LimiterNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}
