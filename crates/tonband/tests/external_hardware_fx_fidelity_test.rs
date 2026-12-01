#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::external_hardware_fx::ExternalHardwareFxNode;

const FRAMES: usize = 4096;
const SAMPLE_RATE: f32 = 44_100.0;

/// When not pinging, the node should pass the return audio through to the output.
/// The `external_hardware_fx` module acts as a send/return loop: it sends
/// `in_audio` to hardware and returns `return_audio` to the output.
#[test]
fn test_external_hardware_fx_returns_return_audio() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ExternalHardwareFxNode::new();

    // in_audio = input signal
    let in_data = vec![0.5_f32; FRAMES * 2];
    let in_buf = harness.create_audio(&in_data, 2);

    // return_audio = "processed" signal from hardware
    let return_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.8
        })
        .collect();
    let return_buf = harness.create_audio(&return_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_buf, return_buf]);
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

    // Output should equal the return audio
    for (i, (&out, &ret)) in out_data.iter().zip(return_data.iter()).enumerate() {
        assert!(
            (out - ret).abs() < 1e-5,
            "Output should match return audio at sample {i}: got {out}, expected {ret}"
        );
    }
}

/// When ping is triggered, the node should send a ping impulse.
#[test]
fn test_external_hardware_fx_ping_impulse() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ExternalHardwareFxNode::new();
    node.trigger_ping();

    let in_data = vec![0.0_f32; FRAMES * 2];
    let in_buf = harness.create_audio(&in_data, 2);

    let return_data = vec![0.0_f32; FRAMES * 2];
    let return_buf = harness.create_audio(&return_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_buf, return_buf]);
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

    // During ping, the output should carry continuous phase-locked MTDM multitone stimulus.
    let peak = out_data.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak > tonband::dsp::mtdm::REFERENCE_AMPLITUDE,
        "Ping mode should emit MTDM multitone stimulus with peak above reference amplitude, got {peak}"
    );
    for f in 0..FRAMES {
        let expected = tonband::dsp::mtdm::synthesize_frame(f as u64);
        assert!(
            (out_data[f * 2] - expected).abs() < 1e-6,
            "MTDM left channel mismatch at frame {f}"
        );
        assert!(
            (out_data[f * 2 + 1] - expected).abs() < 1e-6,
            "MTDM right channel mismatch at frame {f}"
        );
    }
}

/// With zero return audio and no ping, output should be silent.
#[test]
fn test_external_hardware_fx_no_return_is_silent() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = ExternalHardwareFxNode::new();

    let in_data = vec![0.5_f32; FRAMES * 2];
    let in_buf = harness.create_audio(&in_data, 2);

    let return_data = vec![0.0_f32; FRAMES * 2];
    let return_buf = harness.create_audio(&return_data, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_buf, return_buf]);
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

    // Output should be the zero return audio
    assert!(
        out_data.iter().all(|&x| x.abs() < 1e-6),
        "Zero return audio should produce silent output"
    );
}
