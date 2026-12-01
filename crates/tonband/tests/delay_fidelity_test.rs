#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{graph::GraphNode, modules::delay::DelayNode};

#[test]
fn test_delay_fidelity() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut delay = DelayNode::new();
    delay.sample_rate = 44_100.0;

    // Set parameters
    delay.set_parameter("time", harness.create_control(0.1)); // 100ms = 4410 samples
    delay.set_parameter("feedback", harness.create_control(0.5));
    delay.set_parameter("mix", harness.create_control(1.0)); // 100% wet

    // Create an input signal with an impulse at the beginning
    let frames = 10_000;
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);

    // Process
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut delay,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check t=0 (should be zero because it's 100% wet and delay is 100ms)
    assert_eq!(out_data[0], 0.0, "100% wet should have 0.0 output at t=0");

    // First repeat at t=4410: 1e-4 tolerance allows FP feedback accumulation.
    assert!(
        (out_data[4410] - 1.0).abs() < 1e-4,
        "Expected first repeat at t=4410 to be 1.0, got {}",
        out_data[4410]
    );

    // Second repeat at t=8820: feedback attenuation + warm analog tape-style feedback damping
    // (one-pole LP at 16000 * (750/16000)^0.5 Hz and one-pole HP at 90 Hz at 44.1 kHz).
    let lp_cutoff = 16_000.0_f32 * (750.0_f32 / 16_000.0_f32).powf(0.5);
    let alpha_lp = 1.0 - (-core::f32::consts::TAU * lp_cutoff / 44_100.0).exp();
    let alpha_hp = 1.0 - (-core::f32::consts::TAU * 90.0 / 44_100.0).exp();
    let expected_second = alpha_lp * (1.0 - alpha_hp) * 0.5;
    assert!(
        (out_data[8820] - expected_second).abs() < 1e-3,
        "Expected second repeat at t=8820 to be ~{expected_second:.5} due to feedback damping, got {}",
        out_data[8820]
    );

    // Verify values between repeats are zero
    for &val in out_data.iter().take(4410).skip(1) {
        assert_eq!(val, 0.0, "Signal between repeats should be zero");
    }
}

#[test]
fn test_delay_mix_and_feedback() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut delay = DelayNode::new();
    delay.sample_rate = 44_100.0;

    delay.set_parameter("time", harness.create_control(0.1));
    delay.set_parameter("feedback", harness.create_control(0.25));
    delay.set_parameter("mix", harness.create_control(0.5)); // 50/50 mix

    let frames = 10_000;
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0;

    let input_buf = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut delay,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // t=0: input=1.0, delayed=0.0 -> out = 1*0.5 + 0 = 0.5. buffer=1.0
    assert!(
        (out_data[0] - 0.5).abs() < 1e-4,
        "Expected t=0 to be 0.5, got {}",
        out_data[0]
    );

    // t=4410: input=0.0, delayed=1.0 -> out = 0 + 1.0*0.5 = 0.5. buffer = 0.0 + 1.0*0.25 = 0.25
    assert!(
        (out_data[4410] - 0.5).abs() < 1e-4,
        "Expected t=4410 to be 0.5, got {}",
        out_data[4410]
    );

    // t=8820: input=0.0, delayed=0.25 * damping * mix(0.5).
    let lp_cutoff = 16_000.0_f32 * (750.0_f32 / 16_000.0_f32).powf(0.5);
    let alpha_lp = 1.0 - (-core::f32::consts::TAU * lp_cutoff / 44_100.0).exp();
    let alpha_hp = 1.0 - (-core::f32::consts::TAU * 90.0 / 44_100.0).exp();
    let expected_second = alpha_lp * (1.0 - alpha_hp) * 0.25 * 0.5;
    assert!(
        (out_data[8820] - expected_second).abs() < 1e-3,
        "Expected t=8820 to be ~{expected_second:.5} with feedback damping, got {}",
        out_data[8820]
    );
}

#[test]
fn test_delay_stereo() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut delay = DelayNode::new();
    delay.sample_rate = 44_100.0;

    delay.set_parameter("time", harness.create_control(0.1));
    delay.set_parameter("feedback", harness.create_control(0.5));
    delay.set_parameter("mix", harness.create_control(1.0));

    let frames = 10_000;
    // Interleaved stereo buffer: 10_000 frames * 2 channels = 20_000 samples
    let mut input_data = vec![0.0; frames * 2];
    // Impulse on Left channel at t=0
    input_data[0] = 1.0;
    // Impulse on Right channel at t=1 (frame 0, channel 1)
    input_data[1] = 0.5;

    let input_buf = harness.create_audio(&input_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut delay,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check t=0
    assert_eq!(out_data[0], 0.0);
    assert_eq!(out_data[1], 0.0);

    // Check t=4410 (frame 4410, so index 4410 * 2 = 8820)
    assert!(
        (out_data[8820] - 1.0).abs() < 1e-4,
        "Left channel delay failed. Got: {}",
        out_data[8820]
    );
    assert!(
        (out_data[8821] - 0.5).abs() < 1e-4,
        "Right channel delay failed. Got: {}",
        out_data[8821]
    );
}
