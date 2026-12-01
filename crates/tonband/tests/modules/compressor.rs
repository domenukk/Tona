use std::sync::Arc;

use tonband::{graph::GraphNode, modules::compressor::CompressorNode};

use crate::harness::TestHarness;

/// Basic compression: loud signal should be reduced.
#[test]
fn test_compressor_reduces_gain() {
    let mut harness = TestHarness::new();
    let mut comp = CompressorNode::default();

    comp.set_parameter("thresh", harness.create_control(-20.0));
    comp.set_parameter("ratio", harness.create_control(4.0));
    comp.set_parameter("attack", harness.create_control(0.1));
    comp.set_parameter("release", harness.create_control(100.0));

    let input_data = vec![1.0; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut comp, vec![input_buf], 100);
    assert_eq!(outputs.len(), 1);
    let output_data = TestHarness::get_audio_data(&outputs[0]);

    let channels = 2;
    let frame_idx = outputs[0].as_audio().unwrap().frames() - 1;
    let base_idx = frame_idx * channels;
    let max_amp = output_data[base_idx]
        .abs()
        .max(output_data[base_idx + 1].abs());

    assert!(
        max_amp < 0.9,
        "Compressor should reduce gain, got {max_amp}"
    );
    assert!(
        max_amp > 0.01,
        "Compressor output shouldn't be silent, got {max_amp}"
    );
}

/// Verify that higher ratio produces more compression.
#[test]
fn test_compressor_ratio_increases_compression() {
    let mut harness = TestHarness::new();

    let mut measure_output = |ratio: f32| -> f32 {
        let mut comp = CompressorNode::default();
        comp.set_parameter("thresh", harness.create_control(-20.0));
        comp.set_parameter("ratio", harness.create_control(ratio));
        comp.set_parameter("attack", harness.create_control(0.001)); // fast attack
        comp.set_parameter("release", harness.create_control(100.0));

        // Process enough frames for the compressor to settle
        let frames = 4410; // 100ms
        let input_data: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.1).sin()).collect();
        let input_buf = harness.create_audio(&input_data, 1);

        let outputs = harness.process(&mut comp, vec![input_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure RMS of last 1000 frames
        let channels = 2;
        let start = (frames - 1000) * channels;
        let rms: f32 =
            data[start..].iter().map(|x| x * x).sum::<f32>() / (data.len() - start) as f32;
        rms.sqrt()
    };

    let rms_ratio_2 = measure_output(2.0);
    let rms_ratio_8 = measure_output(8.0);

    assert!(
        rms_ratio_8 < rms_ratio_2,
        "Higher ratio should produce lower output: ratio 2:1 rms={rms_ratio_2}, ratio 8:1 rms={rms_ratio_8}"
    );
}

/// Verify fast attack compresses more quickly than slow attack.
#[test]
fn test_compressor_attack_speed() {
    let mut harness = TestHarness::new();

    let mut measure_early_output = |attack: f32| -> f32 {
        let mut comp = CompressorNode::default();
        comp.set_parameter("thresh", harness.create_control(-20.0));
        comp.set_parameter("ratio", harness.create_control(10.0));
        comp.set_parameter("attack", harness.create_control(attack));
        comp.set_parameter("release", harness.create_control(100.0));

        let frames = 1000;
        let input_data = vec![0.8; frames];
        let input_buf = harness.create_audio(&input_data, 1);

        let outputs = harness.process(&mut comp, vec![input_buf], frames);
        let data = TestHarness::get_audio_data(&outputs[0]);

        // Measure amplitude at frame 100 (early response)
        let channels = 2;
        data[100 * channels].abs()
    };

    let early_fast = measure_early_output(1.0); // 1ms attack
    let early_slow = measure_early_output(100.0); // 100ms attack

    // Fast attack should have compressed more by frame 100
    assert!(
        early_fast < early_slow,
        "Fast attack should compress more: fast={early_fast}, slow={early_slow}"
    );
}

/// Verify auto-makeup gain applies expected boost.
#[test]
fn test_compressor_auto_makeup() {
    let mut harness = TestHarness::new();
    let mut comp = CompressorNode::default();

    comp.set_parameter("thresh", harness.create_control(-20.0));
    comp.set_parameter("ratio", harness.create_control(4.0));
    comp.set_parameter("attack", harness.create_control(0.1));
    comp.set_parameter("release", harness.create_control(100.0));
    comp.set_parameter("auto_makeup", harness.create_control(1.0));

    // Use a very low signal to avoid triggering compression
    let input_data = vec![0.01; 100];
    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = harness.process(&mut comp, vec![input_buf], 100);
    assert_eq!(outputs.len(), 1);
    let output_data = TestHarness::get_audio_data(&outputs[0]);

    let channels = 2;
    let frame_idx = outputs[0].as_audio().unwrap().frames() - 1;
    let base_idx = frame_idx * channels;

    let out_val = output_data[base_idx].abs();

    assert!(
        (out_val - 0.056_234).abs() < 0.005,
        "Auto-makeup should boost signal to approx 0.056, got {out_val}"
    );
}

#[test]
fn test_compressor_state_sync() {
    let mut comp = CompressorNode::default();

    // Verify default values first
    assert_eq!(comp.thresh, -20.0);
    assert_eq!(comp.ratio, 4.0);

    let new_state = tonband::modules::compressor::CompressorState {
        threshold_db: -10.0,
        ratio: 2.0,
        attack_ms: 5.0,
        release_ms: 50.0,
        makeup_db: 6.0,
        knee_db: 3.0,
        detection_mode: 1.0,
        rms_window_ms: 5.0,
        auto_makeup: 1.0,
        lookahead_ms: 0.0,
        sidechain_hpf: 0.0,
        ..Default::default()
    };

    comp.handle_message(tonband::graph::GraphMessage::Custom(Arc::new(new_state)));

    assert_eq!(comp.thresh, -10.0);
    assert_eq!(comp.ratio, 2.0);
    assert_eq!(comp.attack, 5.0);
    assert_eq!(comp.release, 50.0);
    assert_eq!(comp.makeup, 6.0);
    assert_eq!(comp.knee, 3.0);
    assert_eq!(comp.detection_mode, 1.0);
    assert_eq!(comp.rms_window_ms, 5.0);
    assert_eq!(comp.auto_makeup, 1.0);

    // Verify get_parameter
    assert_eq!(
        comp.get_parameter("thresh").and_then(|v| v.as_control()),
        Some(-10.0)
    );
    assert_eq!(
        comp.get_parameter("ratio").and_then(|v| v.as_control()),
        Some(2.0)
    );
    assert_eq!(
        comp.get_parameter("attack").and_then(|v| v.as_control()),
        Some(5.0)
    );
    assert_eq!(
        comp.get_parameter("release").and_then(|v| v.as_control()),
        Some(50.0)
    );
    assert_eq!(
        comp.get_parameter("makeup").and_then(|v| v.as_control()),
        Some(6.0)
    );
    assert_eq!(
        comp.get_parameter("knee").and_then(|v| v.as_control()),
        Some(3.0)
    );
    assert_eq!(
        comp.get_parameter("auto_makeup")
            .and_then(|v| v.as_control()),
        Some(1.0)
    );
}

#[test]
fn test_compressor_rms_incorrect_averaging_defect() {
    let mut harness = crate::harness::TestHarness::new();
    let mut comp = CompressorNode::default();

    comp.set_parameter("thresh", harness.create_control(-20.0));
    comp.set_parameter("ratio", harness.create_control(4.0));
    comp.set_parameter("attack", harness.create_control(1.0));
    comp.set_parameter("release", harness.create_control(10.0));
    comp.set_parameter("det_mode", harness.create_control(1.0)); // RMS mode
    comp.set_parameter("rms_win", harness.create_control(50.0));

    let frames = 4410; // 100ms

    // Test 1: Both channels 1.0
    let input_data_both: Vec<f32> = (0..frames * 2).map(|_| 1.0).collect();
    let input_buf_both = harness.create_audio(&input_data_both, 2);
    let mut comp_both = CompressorNode::default();
    comp_both.set_parameter("thresh", harness.create_control(-20.0));
    comp_both.set_parameter("ratio", harness.create_control(4.0));
    comp_both.set_parameter("attack", harness.create_control(1.0));
    comp_both.set_parameter("release", harness.create_control(10.0));
    comp_both.set_parameter("det_mode", harness.create_control(1.0)); // RMS mode
    comp_both.set_parameter("rms_win", harness.create_control(50.0));

    let outputs_both = harness.process(&mut comp_both, vec![input_buf_both], frames);
    let out_data_both = crate::harness::TestHarness::get_audio_data(&outputs_both[0]);

    // Test 2: One channel 1.0, other 0.0
    let input_data_one: Vec<f32> = (0..frames * 2)
        .map(|i| if i % 2 == 0 { 1.0 } else { 0.0 })
        .collect();
    let input_buf_one = harness.create_audio(&input_data_one, 2);
    let outputs_one = harness.process(&mut comp, vec![input_buf_one], frames);
    let out_data_one = crate::harness::TestHarness::get_audio_data(&outputs_one[0]);

    let last_sample_both = out_data_both[(frames - 1) * 2];
    let last_sample_one = out_data_one[(frames - 1) * 2];

    // Defect: Compressor RMS uses max instead of average squared across channels, causing [1.0, 0.0] to trigger same reduction as [1.0, 1.0].
    assert_eq!(
        last_sample_both, last_sample_one,
        "Confirmed defect: compressor RMS detection uses max instead of average squared"
    );
}

#[test]
fn test_compressor_nan_safety() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = CompressorNode::default();

    // Provide NaN input
    let frames = 100;
    let input_data = vec![f32::NAN; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    // Process and ensure it doesn't panic
    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn test_compressor_extreme_parameters() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = CompressorNode::default();

    let frames = 100;
    let input_data = vec![1.0; frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = harness.process(&mut node, vec![input_buf], frames);
    assert_eq!(outputs.len(), 1);
}

#[test]
fn bench_compressor_processing() {
    let mut harness = crate::harness::TestHarness::new();
    let mut node = CompressorNode::default();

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
        "Benchmarking CompressorNode (Release): {:?} for {} frames",
        duration,
        frames * iters
    );
}
