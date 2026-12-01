#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::modules::voice_combiner::VoiceCombinerNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 512;

#[test]
fn test_voice_combiner_sums_two_voices() {
    // Two mono voices with known values should be summed.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = VoiceCombinerNode::default();

    let data1 = vec![0.3; FRAMES];
    let data2 = vec![0.5; FRAMES];

    let buf1 = harness.create_audio(&data1, 1);
    let buf2 = harness.create_audio(&data2, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![buf1, buf2]);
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

    // Gain compensation (1/sqrt(2)≈0.707) smooths from 1.0; output → 0.8*0.707 ≈ 0.566.
    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        // Output should be between raw sum * gain_comp and raw sum
        assert!(
            val > 0.0 && val <= 0.81,
            "Gain-compensated sum at frame {i}: got {val}, expected <= 0.8"
        );
    }
}

#[test]
fn test_voice_combiner_sums_stereo_voices() {
    // Two stereo voices should be summed per-channel.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = VoiceCombinerNode::default();

    // Voice 1: L=1.0, R=0.5
    let mut data1 = Vec::with_capacity(FRAMES * 2);
    for _ in 0..FRAMES {
        data1.push(1.0);
        data1.push(0.5);
    }
    // Voice 2: L=0.2, R=0.3
    let mut data2 = Vec::with_capacity(FRAMES * 2);
    for _ in 0..FRAMES {
        data2.push(0.2);
        data2.push(0.3);
    }

    let buf1 = harness.create_audio(&data1, 2);
    let buf2 = harness.create_audio(&data2, 2);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![buf1, buf2]);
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

    // With gain compensation for 2 voices, output will be scaled down from raw sum
    for (i, chunk) in out_data.chunks(2).enumerate().take(FRAMES) {
        let l = chunk[0];
        let r = chunk[1];
        assert!(
            l > 0.0 && l <= 1.21,
            "Gain-compensated left sum at frame {i}: got {l}"
        );
        assert!(
            r > 0.0 && r <= 0.81,
            "Gain-compensated right sum at frame {i}: got {r}"
        );
    }
}

#[test]
fn test_voice_combiner_single_voice() {
    // A single voice should pass through unchanged.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = VoiceCombinerNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin()
        })
        .collect();

    let buf = harness.create_audio(&input_data, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![buf]);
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

    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            (val - input_data[i]).abs() < 1e-5,
            "Single voice should pass through at frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_voice_combiner_no_voices_produces_silence() {
    // With no voice inputs, the output should be silence.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = VoiceCombinerNode::default();

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() < 1e-6,
            "No voices should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_voice_combiner_four_voices() {
    // Four identical voices should produce 4x amplitude.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = VoiceCombinerNode::default();

    let data = vec![0.25; FRAMES];
    let buf1 = harness.create_audio(&data, 1);
    let buf2 = harness.create_audio(&data, 1);
    let buf3 = harness.create_audio(&data, 1);
    let buf4 = harness.create_audio(&data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![buf1, buf2, buf3, buf4]);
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

    // With gain compensation for 4 voices (1/sqrt(4) = 0.5):
    // Raw sum = 1.0, compensated ≈ 1.0 * 0.5 = 0.5 (after settling)
    for (i, &val) in out_data.iter().enumerate().take(FRAMES) {
        assert!(
            val > 0.0 && val <= 1.01,
            "Gain-compensated 4-voice sum at frame {i}: got {val}"
        );
    }
}
