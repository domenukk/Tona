// SPDX-License-Identifier: MIT OR Apache-2.0

mod harness;

use harness::TestHarness;
use tonband::modules::delay::DelayNode;

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_ping_pong_delay_alternating_channels() {
    // An impulse should appear first in the left channel, then in the right,
    // alternating with each delay tap.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DelayNode::new();
    node.sample_rate = SAMPLE_RATE;

    let delay_time = 0.1; // 100ms = 4410 samples
    let delay_samples = (delay_time * SAMPLE_RATE) as usize;
    let frames = delay_samples * 4; // enough for 3 taps

    // Stereo impulse at t=0
    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0; // L
    input_data[1] = 1.0; // R

    let in_signal = harness.create_audio(&input_data, 2);
    let time = harness.create_control(delay_time);
    let feedback = harness.create_control(0.8);
    let mix = harness.create_control(1.0); // 100% wet
    let spread = harness.create_control(1.0); // full stereo

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            time,
            feedback,
            mix,
            harness.create_control(1.0), // mode: PingPong
            spread,
            harness.create_control(0.0),  // pitch
            harness.create_control(0.05), // size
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // First delay tap at t=delay_samples: should be in LEFT channel
    let tap1_l = out_data[delay_samples * 2];
    let tap1_r = out_data[delay_samples * 2 + 1];
    assert!(
        tap1_l.abs() > 0.1,
        "First tap should have energy in left channel: L={tap1_l}"
    );
    assert!(
        tap1_l.abs() > tap1_r.abs(),
        "First tap should be louder in L ({tap1_l}) than R ({tap1_r})"
    );

    // Second delay tap at t=2*delay_samples: should be in RIGHT channel
    let tap2_l = out_data[delay_samples * 2 * 2];
    let tap2_r = out_data[delay_samples * 2 * 2 + 1];
    assert!(
        tap2_r.abs() > 0.01,
        "Second tap should have energy in right channel: R={tap2_r}"
    );
    assert!(
        tap2_r.abs() > tap2_l.abs(),
        "Second tap should be louder in R ({tap2_r}) than L ({tap2_l})"
    );
}

#[test]
fn test_ping_pong_delay_feedback_decay() {
    // Each successive tap should be quieter due to feedback < 1.0.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DelayNode::new();
    node.sample_rate = SAMPLE_RATE;

    let delay_time = 0.05; // 50ms
    let delay_samples = (delay_time * SAMPLE_RATE) as usize;
    let frames = delay_samples * 6;

    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;

    let in_signal = harness.create_audio(&input_data, 2);
    let time = harness.create_control(delay_time);
    let feedback = harness.create_control(0.5);
    let mix = harness.create_control(1.0);
    let spread = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            time,
            feedback,
            mix,
            harness.create_control(1.0), // mode: PingPong
            spread,
            harness.create_control(0.0),  // pitch
            harness.create_control(0.05), // size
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Measure peak amplitude at each tap
    let tap1_peak = {
        let l = out_data[delay_samples * 2].abs();
        let r = out_data[delay_samples * 2 + 1].abs();
        l.max(r)
    };
    let tap2_peak = {
        let l = out_data[delay_samples * 2 * 2].abs();
        let r = out_data[delay_samples * 2 * 2 + 1].abs();
        l.max(r)
    };
    let tap3_peak = {
        let l = out_data[delay_samples * 3 * 2].abs();
        let r = out_data[delay_samples * 3 * 2 + 1].abs();
        l.max(r)
    };

    assert!(
        tap1_peak > tap2_peak,
        "Tap 1 ({tap1_peak}) should be louder than tap 2 ({tap2_peak})"
    );
    assert!(
        tap2_peak > tap3_peak,
        "Tap 2 ({tap2_peak}) should be louder than tap 3 ({tap3_peak})"
    );
}

#[test]
fn test_ping_pong_delay_dry_wet_mix() {
    // With mix=0.0, output should be the dry signal.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DelayNode::new();
    node.sample_rate = SAMPLE_RATE;

    let frames = 2048;
    let input_data: Vec<f32> = (0..frames * 2)
        .map(|i| {
            let frame = i / 2;
            let t = frame as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 2);
    let time = harness.create_control(0.1);
    let feedback = harness.create_control(0.5);
    let mix = harness.create_control(0.0); // all dry
    let spread = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            time,
            feedback,
            mix,
            harness.create_control(1.0), // mode: PingPong
            spread,
            harness.create_control(0.0),  // pitch
            harness.create_control(0.05), // size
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // With smoothing, mix converges from default (0.5) to 0.0 over the block.
    // Check the last quarter where the smoother has fully converged.
    let start = frames * 2 / 2; // second half of the block
    for (i, &val) in out_data
        .iter()
        .enumerate()
        .skip(start)
        .take(frames * 2 - start)
    {
        assert!(
            (val - input_data[i]).abs() < 0.01,
            "Mix=0 should output dry signal at sample {i}, got {val} expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_ping_pong_delay_silence_produces_silence() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DelayNode::new();
    node.sample_rate = SAMPLE_RATE;

    let frames = 2048;
    let input_data = vec![0.0; frames * 2];

    let in_signal = harness.create_audio(&input_data, 2);
    let time = harness.create_control(0.1);
    let feedback = harness.create_control(0.5);
    let mix = harness.create_control(1.0);
    let spread = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            time,
            feedback,
            mix,
            harness.create_control(1.0), // mode: PingPong
            spread,
            harness.create_control(0.0),  // pitch
            harness.create_control(0.05), // size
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "Silence in should produce silence out at sample {i}, got {val}"
        );
    }
}
