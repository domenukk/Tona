#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::dj_timecode::DjTimecodeNode;

const FRAMES: usize = 4096;
const SAMPLE_RATE: f32 = 44_100.0;
const CARRIER_FREQ: f32 = 1000.0;

/// A timecode vinyl at 33⅓ RPM plays back a 1 kHz carrier; feeding such a
/// quadrature pair (L=sin, R=cos) should produce a speed estimate near 1.0.
#[test]
fn test_dj_timecode_stationary_carrier_gives_unity_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let node = DjTimecodeNode {
        sample_rate: SAMPLE_RATE,
        carrier_freq: CARRIER_FREQ,
        ..DjTimecodeNode::default()
    };
    let mut node = node;

    // Timecode needs stereo quadrature: L=sin(ωt), R=cos(ωt)
    let input_data: Vec<f32> = (0..FRAMES)
        .flat_map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            let phase = 2.0 * core::f32::consts::PI * CARRIER_FREQ * t;
            [phase.sin(), phase.cos()]
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let carrier_param = harness.create_control(CARRIER_FREQ);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, carrier_param]);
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

    // After a settling period, the speed output should converge near 1.0
    let settle = FRAMES / 4;
    let mut avg_speed = 0.0_f64;
    let count = (FRAMES - settle) as f64;
    for &val in out_data.iter().skip(settle) {
        avg_speed += f64::from(val.abs());
    }
    avg_speed /= count;

    assert!(
        (0.5..2.0).contains(&avg_speed),
        "1 kHz carrier at reference speed should give speed ~1.0; avg = {avg_speed}"
    );
}

/// Silence input should produce zero speed output.
#[test]
fn test_dj_timecode_silence_gives_zero_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let node = DjTimecodeNode {
        sample_rate: SAMPLE_RATE,
        ..DjTimecodeNode::default()
    };
    let mut node = node;

    let input_data = vec![0.0_f32; FRAMES * 2];
    let input_buf = harness.create_audio(&input_data, 2);
    let carrier_param = harness.create_control(CARRIER_FREQ);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, carrier_param]);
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

    let rms: f64 = out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / FRAMES as f64;
    let rms = rms.sqrt();
    assert!(
        rms < 0.1,
        "Silence input should give near-zero speed; RMS = {rms}"
    );
}

/// A carrier at 2x the reference frequency should give roughly 2.0 speed.
#[test]
fn test_dj_timecode_double_speed() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let node = DjTimecodeNode {
        sample_rate: SAMPLE_RATE,
        carrier_freq: CARRIER_FREQ,
        ..DjTimecodeNode::default()
    };
    let mut node = node;

    // Generate 2 kHz quadrature pair (2x reference)
    let double_freq = CARRIER_FREQ * 2.0;
    let input_data: Vec<f32> = (0..FRAMES)
        .flat_map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            let phase = 2.0 * core::f32::consts::PI * double_freq * t;
            [phase.sin(), phase.cos()]
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let carrier_param = harness.create_control(CARRIER_FREQ);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, carrier_param]);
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

    // Speed should be approximately 2.0
    let settle = FRAMES / 4;
    let mut avg_speed = 0.0_f64;
    let count = (FRAMES - settle) as f64;
    for &val in out_data.iter().skip(settle) {
        avg_speed += f64::from(val.abs());
    }
    avg_speed /= count;

    assert!(
        (1.5..3.0).contains(&avg_speed),
        "2x carrier frequency should give speed ~2.0; avg = {avg_speed}"
    );
}
