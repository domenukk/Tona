// SPDX-License-Identifier: MIT OR Apache-2.0

#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::delay::DelayNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With mix=0 (fully dry), the output should equal the input.
#[test]
fn test_grain_delay_dry_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DelayNode::new();

    let input_data: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.1).sin()).collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let time_param = harness.create_control(0.25);
    let pitch_param = harness.create_control(0.0);
    let size_param = harness.create_control(0.05);
    let mix_param = harness.create_control(0.0); // fully dry

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            time_param,                  // time
            harness.create_control(0.0), // feedback
            mix_param,                   // mix
            harness.create_control(2.0), // mode: Granular
            harness.create_control(1.0), // spread
            pitch_param,                 // pitch
            size_param,                  // size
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
            "Dry grain delay should pass through at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// With mix=1 (fully wet), the output should contain delayed grains.
/// Feed a constant DC signal and verify the wet output is non-silent.
#[test]
fn test_grain_delay_wet_produces_delayed_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DelayNode::new();

    let input_data = vec![0.5_f32; FRAMES];
    let input_buf = harness.create_audio(&input_data, 1);
    let time_param = harness.create_control(0.1); // 100ms delay
    let pitch_param = harness.create_control(0.0);
    let size_param = harness.create_control(0.05); // 50ms grains
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            time_param,                  // time
            harness.create_control(0.0), // feedback
            mix_param,                   // mix
            harness.create_control(2.0), // mode: Granular
            harness.create_control(1.0), // spread
            pitch_param,                 // pitch
            size_param,                  // size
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

    // After the delay time, the wet output should have non-zero values
    let delay_samples = (0.1 * SAMPLE_RATE) as usize;
    let mut post_delay_energy = 0.0_f64;
    let count = (FRAMES - delay_samples) as f64;
    for &val in out_data.iter().skip(delay_samples) {
        post_delay_energy += f64::from(val).powi(2);
    }
    post_delay_energy = (post_delay_energy / count).sqrt();

    assert!(
        post_delay_energy > 0.01,
        "Grain delay wet output should contain signal after delay time: RMS = {post_delay_energy}"
    );
}

/// Complementary Hann grain windowing must crossfade pitch-shifted grains smoothly
/// without unwindowed wrap jumps while preserving AC signal swing.
#[test]
fn test_grain_delay_produces_windowed_grains() {
    const TEST_FREQ_HZ: f32 = 440.0;
    const DELAY_SECONDS: f32 = 0.05;
    const PITCH_SEMITONES: f32 = 7.0;
    const GRAIN_SIZE_SECONDS: f32 = 0.02;
    const MAX_WINDOWED_STEP: f32 = 0.20;
    const MIN_AC_SPAN: f32 = 0.50;

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DelayNode::new();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| (core::f32::consts::TAU * TEST_FREQ_HZ * (i as f32) / SAMPLE_RATE).sin())
        .collect();
    let input_buf = harness.create_audio(&input_data, 1);
    let time_param = harness.create_control(DELAY_SECONDS);
    let pitch_param = harness.create_control(PITCH_SEMITONES);
    let size_param = harness.create_control(GRAIN_SIZE_SECONDS);
    let mix_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            time_param,                  // time
            harness.create_control(0.0), // feedback
            mix_param,                   // mix
            harness.create_control(2.0), // mode: Granular
            harness.create_control(1.0), // spread
            pitch_param,                 // pitch
            size_param,                  // size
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
    let settle_frames = ((DELAY_SECONDS + GRAIN_SIZE_SECONDS * 3.0) * SAMPLE_RATE) as usize;
    let settled = &out_data[settle_frames..];
    let (min_val, max_val) = settled
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let max_step = settled
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);

    assert!(
        max_val - min_val > MIN_AC_SPAN,
        "Pitch-shifted granular output must carry AC waveform span: min={min_val}, max={max_val}"
    );
    assert!(
        max_step < MAX_WINDOWED_STEP,
        "Hann grain windowing must suppress grain-wrap step discontinuities: max_step={max_step}"
    );
}

/// Verify that mix=0.5 blends dry and wet signals.
#[test]
fn test_grain_delay_half_mix() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DelayNode::new();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin()
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let time_param = harness.create_control(0.1);
    let pitch_param = harness.create_control(0.0);
    let size_param = harness.create_control(0.05);
    let mix_param = harness.create_control(0.5);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            time_param,                  // time
            harness.create_control(0.0), // feedback
            mix_param,                   // mix
            harness.create_control(2.0), // mode: Granular
            harness.create_control(1.0), // spread
            pitch_param,                 // pitch
            size_param,                  // size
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

    // Early samples (before delay kicks in) should be ~0.5 * input (dry portion only)
    for i in 0..20 {
        let expected_dry = input_data[i] * 0.5;
        assert!(
            (out_data[i] - expected_dry).abs() < 0.2,
            "Early output should be approximately 0.5*input at frame {i}: got {}, expected ~{expected_dry}",
            out_data[i]
        );
    }
}
