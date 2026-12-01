#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::flanger::FlangerNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With mix=0 (fully dry), the output should equal the input.
#[test]
fn test_flanger_dry_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FlangerNode::new();

    let input_data: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.1).sin()).collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(0.5);
    let depth_param = harness.create_control(0.5);
    let feedback_param = harness.create_control(0.5);
    let mix_param = harness.create_control(0.0); // fully dry

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            rate_param,
            depth_param,
            feedback_param,
            mix_param,
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 1e-5,
            "Dry flanger should pass through at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// Feed an impulse and verify that the flanger produces a delayed copy
/// (comb filtering). The base delay is 1ms = ~44 samples at `44_100` Hz.
#[test]
fn test_flanger_impulse_produces_delayed_copy() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FlangerNode::new();

    let mut input_data = vec![0.0_f32; FRAMES];
    input_data[0] = 1.0; // impulse

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(0.5);
    let depth_param = harness.create_control(0.0); // no modulation for fixed delay
    let feedback_param = harness.create_control(0.0); // no feedback
    let mix_param = harness.create_control(1.0); // fully wet

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            rate_param,
            depth_param,
            feedback_param,
            mix_param,
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Base delay = 1ms = 44.1 samples at 44_100
    let expected_delay = (0.001 * SAMPLE_RATE) as usize;

    // Find the peak in the output after sample 0
    let mut peak_idx = 0;
    let mut peak_val = 0.0_f32;
    for (i, &val) in out_data.iter().enumerate().skip(1) {
        if val.abs() > peak_val {
            peak_val = val.abs();
            peak_idx = i;
        }
    }

    assert!(
        peak_val > 0.5,
        "Should find delayed impulse; peak value = {peak_val}"
    );
    assert!(
        (peak_idx as i32 - expected_delay as i32).unsigned_abs() < 5,
        "Delayed impulse should be near {expected_delay} samples; found at {peak_idx}"
    );
}

/// Feedback should cause the delayed signal to repeat and decay.
#[test]
fn test_flanger_feedback_creates_repeats() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FlangerNode::new();

    let mut input_data = vec![0.0_f32; FRAMES];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(0.5);
    let depth_param = harness.create_control(0.0); // fixed delay
    let feedback_param = harness.create_control(0.7); // moderate feedback
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            rate_param,
            depth_param,
            feedback_param,
            mix_param,
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With feedback, we should see multiple impulse reflections
    let delay_samples = (0.001 * SAMPLE_RATE) as usize;

    // Count peaks above a threshold
    let mut peaks = Vec::new();
    for i in 1..out_data.len() - 1 {
        if out_data[i].abs() > 0.01
            && out_data[i].abs() >= out_data[i - 1].abs()
            && out_data[i].abs() >= out_data[i + 1].abs()
        {
            peaks.push((i, out_data[i].abs()));
        }
    }

    assert!(
        peaks.len() >= 3,
        "Feedback should create at least 3 repetitions; found {} peaks",
        peaks.len()
    );

    // Verify peaks are roughly spaced by the delay time
    if peaks.len() >= 2 {
        let spacing = peaks[1].0 as i32 - peaks[0].0 as i32;
        assert!(
            (spacing - delay_samples as i32).unsigned_abs() < 5,
            "Peak spacing should match delay time: got {spacing}, expected ~{delay_samples}"
        );
    }
}

/// The wet signal should create comb filtering — when mixed with the dry signal,
/// certain frequencies should be reinforced and others cancelled.
#[test]
fn test_flanger_comb_filtering() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = FlangerNode::new();

    // White noise-like signal (pseudo-random deterministic)
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            // Simple PRNG for deterministic test signal
            let x = ((i as u32).wrapping_mul(1_103_515_245).wrapping_add(12_345) >> 16) as f32;
            x / 32_768.0 - 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(0.5);
    let depth_param = harness.create_control(0.0); // fixed delay for clean comb
    let feedback_param = harness.create_control(0.5);
    let mix_param = harness.create_control(0.5);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            rate_param,
            depth_param,
            feedback_param,
            mix_param,
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Comb filtering should change the spectral content. Measure RMS difference
    let settle = 200;
    let mut diff_rms = 0.0_f64;
    let count = (FRAMES - settle) as f64;
    for i in settle..FRAMES {
        diff_rms += f64::from(out_data[i] - input_data[i]).powi(2);
    }
    diff_rms = (diff_rms / count).sqrt();

    assert!(
        diff_rms > 0.01,
        "Flanger with mix=0.5 should modify the signal: diff RMS = {diff_rms}"
    );
}
