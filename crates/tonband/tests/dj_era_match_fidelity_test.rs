// #![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::dj_era_match::DjEraMatchNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With amount=0, the output should equal the input (no era matching applied).
#[test]
fn test_dj_era_match_amount_zero_passthrough() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DjEraMatchNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let amount_param = harness.create_control(0.0); // no era matching

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, amount_param]);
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
            "Amount=0 should pass through at frame {i}: got {out}, expected {inp}"
        );
    }
}

/// With amount=1.0, the era match filter should modify the signal.
#[test]
fn test_dj_era_match_full_amount_modifies_signal() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DjEraMatchNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let amount_param = harness.create_control(1.0); // full era matching

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, amount_param]);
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

    // Count differences
    let settle = 200;
    let mut diff_count = 0;
    for i in settle..FRAMES {
        if (out_data[i] - input_data[i]).abs() > 1e-4 {
            diff_count += 1;
        }
    }

    let check_range = FRAMES - settle;
    assert!(
        diff_count > check_range / 3,
        "Full era match should modify the signal: {diff_count}/{check_range} frames differed"
    );
}

/// Era match should preserve overall signal energy (it's a tonal shaping filter, not gain).
#[test]
fn test_dj_era_match_preserves_energy() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DjEraMatchNode::default();

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 1);
    let amount_param = harness.create_control(0.5);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf, amount_param]);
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

    let settle = 200;
    let count = (FRAMES - settle) as f64;
    let mut in_rms = 0.0_f64;
    let mut out_rms = 0.0_f64;
    for i in settle..FRAMES {
        in_rms += f64::from(input_data[i]).powi(2);
        out_rms += f64::from(out_data[i]).powi(2);
    }
    in_rms = (in_rms / count).sqrt();
    out_rms = (out_rms / count).sqrt();

    // Energy should be comparable (within 6dB / factor of 2)
    assert!(
        out_rms > in_rms * 0.25 && out_rms < in_rms * 4.0,
        "Era match should preserve rough energy: in={in_rms}, out={out_rms}"
    );
}
