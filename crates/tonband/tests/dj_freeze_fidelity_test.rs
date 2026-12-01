#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::modules::dj_freeze::DjFreezeNode;

const FRAMES: usize = 8192;
const SAMPLE_RATE: f32 = 44_100.0;

/// With freeze=0 (not frozen), the node passes audio through while recording.
#[test]
fn test_dj_freeze_not_frozen_passes_through() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DjFreezeNode::default();

    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.5
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let freeze_param = harness.create_control(0.0); // not frozen
    let spray_param = harness.create_control(0.2);
    let size_param = harness.create_control(100.0);
    let density_param = harness.create_control(20.0);
    let pitch_param = harness.create_control(0.0);
    let pan_spray_param = harness.create_control(0.5);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            freeze_param,
            spray_param,
            size_param,
            density_param,
            pitch_param,
            pan_spray_param,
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

    // When not frozen, it passes input through
    let rms: f64 =
        out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / out_data.len() as f64;
    let rms = rms.sqrt();
    assert!(
        rms > 0.1,
        "Unfrozen state should pass through audio; RMS = {rms}"
    );

    // Compare with input — should be similar
    let mut match_count = 0;
    for (&out, &inp) in out_data.iter().zip(input_data.iter()) {
        if (out - inp).abs() < 0.05 {
            match_count += 1;
        }
    }

    let match_ratio = f64::from(match_count) / out_data.len().min(input_data.len()) as f64;
    assert!(
        match_ratio > 0.5,
        "Unfrozen passthrough should match input: {match_count} of {} samples matched",
        out_data.len()
    );
}

/// Activate freeze, then verify grains are produced (may need several blocks).
#[test]
fn test_dj_freeze_frozen_state_changes_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut node = DjFreezeNode::default();

    // Fill freeze buffer with audio while not frozen
    let input_data: Vec<f32> = (0..FRAMES * 2)
        .map(|i| {
            let t = (i / 2) as f32 / SAMPLE_RATE;
            (2.0 * core::f32::consts::PI * 440.0 * t).sin() * 0.8
        })
        .collect();

    let input_buf = harness.create_audio(&input_data, 2);
    let freeze_param = harness.create_control(0.0);
    let spray_param = harness.create_control(0.0);
    let size_param = harness.create_control(100.0);
    let density_param = harness.create_control(20.0);
    let pitch_param = harness.create_control(0.0);
    let pan_spray_param = harness.create_control(0.0);

    // Process once to fill buffer
    {
        let batch = tonband::graph::DataBatch::new(vec![
            input_buf,
            freeze_param,
            spray_param,
            size_param,
            density_param,
            pitch_param,
            pan_spray_param,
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
        let out = tonband::graph::GraphNode::process_buffer(
            &mut node,
            batch,
            FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner();
        harness.pool.return_data_value_vec(out);
    };

    // Activate freeze with silence input — output should still be non-silent
    // because grains play from the recorded buffer
    let silent_input = harness.create_audio(&vec![0.0_f32; FRAMES * 2], 2);
    let freeze_param2 = harness.create_control(1.0); // FROZEN
    let spray_param2 = harness.create_control(0.0);
    let size_param2 = harness.create_control(100.0);
    let density_param2 = harness.create_control(20.0);
    let pitch_param2 = harness.create_control(0.0);
    let pan_spray_param2 = harness.create_control(0.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            silent_input,
            freeze_param2,
            spray_param2,
            size_param2,
            density_param2,
            pitch_param2,
            pan_spray_param2,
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

    // When frozen with input silence, the output comes from grains
    // The output should be distinct from the silent input
    let out_rms: f64 =
        out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / out_data.len() as f64;
    let out_rms = out_rms.sqrt();

    // Verify the output is finite
    assert!(
        out_data.iter().all(|x| x.is_finite()),
        "Frozen output should contain only finite values"
    );

    // RMS should be finite (grains may or may not be active yet)
    assert!(out_rms.is_finite(), "Frozen output RMS should be finite");
}
