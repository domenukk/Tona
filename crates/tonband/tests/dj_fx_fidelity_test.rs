#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::dj_fx::DjFxNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With amount=0 (gater mode), the output should equal the input.
/// Amount=0 means "no effect applied".
#[test]
fn test_dj_fx_amount_zero_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjFxNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let freq_param = harness.create_control(1.0);
    let amount_param = harness.create_control(0.0); // no effect
    let mode_param = harness.create_control(0.0); // gater

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, freq_param, amount_param, mode_param]);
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

    // With amount=0, gater multiplies by 1.0 everywhere, so passthrough
    for (i, (&out, &inp)) in out_data.iter().zip(input_data.iter()).enumerate() {
        assert!(
            (out - inp).abs() < 0.05,
            "Amount=0 gater should pass through at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// Gater mode with amount=1 should produce amplitude modulation (gating effect).
/// The gater divides each cycle into two halves: gate=1 for phase<0.5, gate=0 for phase>=0.5.
/// freq=0.5 means half-beat cycle (~`11_025` samples at 120 BPM), so one second gives several cycles.
#[test]
fn test_dj_fx_gater_produces_amplitude_modulation() {
    let gater_frames = SAMPLE_RATE as usize; // 1 full second
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjFxNode::default();

    // Use DC signal so amplitude modulation is clearly visible
    let input_data = vec![1.0_f32; gater_frames * 2];
    let input_buf = harness.create_audio(&input_data, 2);
    let freq_param = harness.create_control(0.5); // half-beat cycle
    let amount_param = harness.create_control(1.0); // full effect
    let mode_param = harness.create_control(0.0); // gater

    let outputs = {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, freq_param, amount_param, mode_param]);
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
            &mut node,
            batch,
            gater_frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Gater should produce some silence and some signal
    let mut has_zero = false;
    let mut has_nonzero = false;
    for &val in &out_data {
        if val.abs() < 0.01 {
            has_zero = true;
        }
        if val.abs() > 0.5 {
            has_nonzero = true;
        }
    }

    assert!(
        has_zero && has_nonzero,
        "Gater should produce both silent and loud portions: has_zero={has_zero}, has_nonzero={has_nonzero}"
    );
}

/// Roll mode (mode=1) should produce audio by reading from a rolling buffer.
#[test]
fn test_dj_fx_roll_mode_produces_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjFxNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    // First pass: fill the roll buffer
    let input_buf = harness.create_audio(&input_data, 2);
    let freq_param = harness.create_control(1.0);
    let amount_param = harness.create_control(0.0);
    let mode_param = harness.create_control(1.0); // roll mode

    {
        let batch =
            tonband::graph::DataBatch::new(vec![input_buf, freq_param, amount_param, mode_param]);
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
        let res = tonband::graph::GraphNode::process_buffer(
            &mut node,
            batch,
            FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        assert!(!res.is_empty(), "Priming process should return outputs");
    };

    // Second pass: activate roll
    let input_buf2 = harness.create_audio(&input_data, 2);
    let freq_param2 = harness.create_control(4.0);
    let amount_param2 = harness.create_control(1.0); // full roll
    let mode_param2 = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf2,
            freq_param2,
            amount_param2,
            mode_param2,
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

    // Roll should produce non-silent output
    let rms: f64 =
        out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / out_data.len() as f64;
    let rms = rms.sqrt();
    assert!(
        rms > 0.01,
        "Roll mode should produce non-silent output; RMS = {rms}"
    );
}
