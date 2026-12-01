#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::de_esser::DeEsserNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;
const DEFAULT_THRESHOLD_DB: f32 = -20.0;
const LOW_THRESHOLD_DB: f32 = -26.0;
const HIGH_THRESHOLD_DB: f32 = -0.9;

/// A low-frequency signal should pass through the de-esser mostly unaffected,
/// since the high-pass filter should not detect sibilance in low frequencies.
#[test]
fn test_de_esser_low_freq_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DeEsserNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), FRAMES);

    // 100 Hz sine wave — well below sibilance range
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 100.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let threshold_param = harness.create_control(DEFAULT_THRESHOLD_DB);
    let ratio_param = harness.create_control(5.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, threshold_param, ratio_param]);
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

    // After a short settling period, low-freq should pass through mostly unchanged
    let settle = 200;
    let mut max_diff = 0.0_f32;
    for i in settle..FRAMES {
        let diff = (out_data[i] - input_data[i]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }

    assert!(
        max_diff < 0.15,
        "Low frequency signal should pass through de-esser mostly unchanged; max diff = {max_diff}"
    );
}

/// A high-frequency signal (simulating sibilance) should be attenuated
/// when it exceeds the threshold.
#[test]
fn test_de_esser_attenuates_high_freq() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DeEsserNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), FRAMES);

    // 8000 Hz sine wave at high amplitude — in the sibilance range
    let sibilant_freq = 8000.0;
    let amplitude = 0.9;
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * sibilant_freq * t).sin() * amplitude
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let threshold_param = harness.create_control(LOW_THRESHOLD_DB); // low threshold (dB)
    let ratio_param = harness.create_control(10.0); // high ratio

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, threshold_param, ratio_param]);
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

    // After the envelope settles (a few hundred samples), output should be reduced
    let settle = 500;
    let mut in_rms = 0.0_f64;
    let mut out_rms = 0.0_f64;
    let count = (FRAMES - settle) as f64;
    for i in settle..FRAMES {
        in_rms += f64::from(input_data[i]).powi(2);
        out_rms += f64::from(out_data[i]).powi(2);
    }
    in_rms = (in_rms / count).sqrt();
    out_rms = (out_rms / count).sqrt();

    assert!(
        out_rms < in_rms,
        "De-esser should attenuate sibilant signal: input RMS = {in_rms}, output RMS = {out_rms}"
    );
}

/// With a very high threshold, no attenuation should occur.
#[test]
fn test_de_esser_high_threshold_no_attenuation() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DeEsserNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), FRAMES);

    // 8000 Hz sibilant signal
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 8000.0 * t).sin() * 0.3
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let threshold_param = harness.create_control(HIGH_THRESHOLD_DB); // very high threshold (dB)
    let ratio_param = harness.create_control(5.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, threshold_param, ratio_param]);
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

    // Should pass through nearly unchanged since envelope won't exceed threshold
    let settle = 100;
    let mut max_diff = 0.0_f32;
    for i in settle..FRAMES {
        let diff = (out_data[i] - input_data[i]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }

    assert!(
        max_diff < 0.05,
        "High threshold should prevent attenuation; max diff = {max_diff}"
    );
}

/// Stereo signal should have independent per-channel processing.
#[test]
fn test_de_esser_stereo_processing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DeEsserNode::default();
    node.activate_impl(f64::from(SAMPLE_RATE), FRAMES);

    // Left channel: high-freq sibilant, Right channel: low-freq clean
    let mut input_data = vec![0.0_f32; FRAMES * 2];
    for i in 0..FRAMES {
        let t = i as f32 / SAMPLE_RATE;
        input_data[i * 2] = (2.0 * core::f32::consts::PI * 8000.0 * t).sin() * 0.8; // left: sibilant
        input_data[i * 2 + 1] = (2.0 * core::f32::consts::PI * 200.0 * t).sin() * 0.5; // right: clean
    }

    let input_buf = harness.create_audio(&input_data, 2);
    let threshold_param = harness.create_control(LOW_THRESHOLD_DB);
    let ratio_param = harness.create_control(10.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, threshold_param, ratio_param]);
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

    // Measure RMS for each channel separately
    let settle = 500;
    let count = (FRAMES - settle) as f64;
    let mut left_out_rms = 0.0_f64;
    let mut right_out_rms = 0.0_f64;
    let mut left_in_rms = 0.0_f64;
    let mut right_in_rms = 0.0_f64;

    for i in settle..FRAMES {
        left_out_rms += f64::from(out_data[i * 2]).powi(2);
        right_out_rms += f64::from(out_data[i * 2 + 1]).powi(2);
        left_in_rms += f64::from(input_data[i * 2]).powi(2);
        right_in_rms += f64::from(input_data[i * 2 + 1]).powi(2);
    }

    left_out_rms = (left_out_rms / count).sqrt();
    right_out_rms = (right_out_rms / count).sqrt();
    left_in_rms = (left_in_rms / count).sqrt();
    right_in_rms = (right_in_rms / count).sqrt();

    // Left (sibilant) should be reduced
    assert!(
        left_out_rms < left_in_rms,
        "Sibilant left channel should be attenuated: in={left_in_rms}, out={left_out_rms}"
    );

    // Right (clean) should pass through mostly unchanged
    assert!(
        (right_out_rms - right_in_rms).abs() / right_in_rms < 0.15,
        "Clean right channel should pass through: in={right_in_rms}, out={right_out_rms}"
    );
}
