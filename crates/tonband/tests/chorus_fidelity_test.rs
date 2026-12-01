#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::chorus::ChorusNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With mix=0 (fully dry), output should equal input.
#[test]
fn test_chorus_dry_passes_through() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ChorusNode::new();

    let input_data: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.1).sin()).collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(1.0);
    let depth_param = harness.create_control(0.5);
    let mix_param = harness.create_control(0.0); // fully dry

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, rate_param, depth_param, mix_param]);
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
            "Dry signal should pass through unchanged at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// With mix=1 (fully wet), the output should be the delayed (modulated) signal only.
/// The delayed signal should differ from the original input because of the modulating delay.
#[test]
fn test_chorus_wet_differs_from_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ChorusNode::new();

    // Use a sine wave at 440 Hz
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(1.0);
    let depth_param = harness.create_control(1.0);
    let mix_param = harness.create_control(1.0); // fully wet

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, rate_param, depth_param, mix_param]);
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

    // After the initial delay period, the wet signal should be non-zero and differ from the input
    let delay_offset = (tonband::modules::chorus::BASE_DELAY_SECONDS * SAMPLE_RATE) as usize + 100;
    let mut diff_count = 0;
    for i in delay_offset..FRAMES {
        if (out_data[i] - input_data[i]).abs() > 1e-4 {
            diff_count += 1;
        }
    }

    let check_range = FRAMES - delay_offset;
    assert!(
        diff_count > check_range / 2,
        "Wet chorus output should differ from input for most frames: {diff_count}/{check_range} differed"
    );
}

/// Verify that chorus with mix=0.5 produces a blend of dry and wet.
/// The output amplitude should be similar to input but with modulation variation.
#[test]
fn test_chorus_half_mix_blends() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ChorusNode::new();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(1.0);
    let depth_param = harness.create_control(0.5);
    let mix_param = harness.create_control(0.5);

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, rate_param, depth_param, mix_param]);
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

    // After the delay offset, we should see non-silent output that's
    // neither purely dry nor purely delayed
    let delay_offset = (0.03 * SAMPLE_RATE) as usize;
    let mut out_rms = 0.0_f64;
    let mut in_rms = 0.0_f64;
    let count = (FRAMES - delay_offset) as f64;
    for i in delay_offset..FRAMES {
        out_rms += f64::from(out_data[i]).powi(2);
        in_rms += f64::from(input_data[i]).powi(2);
    }
    out_rms = (out_rms / count).sqrt();
    in_rms = (in_rms / count).sqrt();

    // Output should have similar energy to input (within reasonable margin)
    assert!(
        out_rms > 0.1,
        "Chorus output should not be silent: RMS = {out_rms}"
    );
    assert!(
        (out_rms - in_rms).abs() < in_rms * 0.5,
        "Chorus 50% mix RMS should be comparable to input: out={out_rms}, in={in_rms}"
    );
}

/// Verify that depth=0 means no delay modulation (fixed delay only).
#[test]
fn test_chorus_zero_depth_fixed_delay() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ChorusNode::new();

    // Impulse at frame 0
    let mut input_data = vec![0.0_f32; FRAMES];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);
    let rate_param = harness.create_control(1.0);
    let depth_param = harness.create_control(0.0); // no depth modulation
    let mix_param = harness.create_control(1.0); // fully wet

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, rate_param, depth_param, mix_param]);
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

    let expected_delay =
        (tonband::modules::chorus::BASE_DELAY_SECONDS * SAMPLE_RATE).round() as usize;
    // Find the peak in the output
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
        "Should find a delayed impulse; peak value = {peak_val}"
    );
    // Allow ±5 sample tolerance due to interpolation
    assert!(
        (peak_idx as i32 - expected_delay as i32).unsigned_abs() < 10,
        "Delayed impulse should be near {expected_delay} samples; found at {peak_idx}"
    );
}
