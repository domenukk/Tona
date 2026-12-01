use tonband::modules::distortion::DistortionNode;

mod harness;
use harness::TestHarness;

fn get_magnitude(data: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = data.len();
    let mut real = 0.0;
    let mut imag = 0.0;
    let k = target_freq * n as f32 / sample_rate;
    for (i, &sample) in data.iter().enumerate() {
        let angle = -core::f32::consts::TAU * k * i as f32 / n as f32;
        real += sample * angle.cos();
        imag += sample * angle.sin();
    }
    real.hypot(imag) / (n as f32 / 2.0)
}

#[test]
fn test_distortion_clipping_and_harmonics() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = DistortionNode::default();

    // Create a 1kHz sine wave
    let frames = 44_100; // Exactly 1000 periods of 1kHz sine wave
    let mut input_data = vec![0.0; frames];
    let freq = 1000.0;
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin();
    }

    // 1. Process without distortion (drive = 0.0, but fast_tanh still applies mild soft-clipping).
    node.drive = 0.0;
    node.mix = 1.0;
    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
    let out_data_no_drive = TestHarness::get_audio_data(&outputs[0]);

    // 2. Process with heavy distortion (drive = 1.0)
    node.drive = 1.0;
    node.mix = 1.0;
    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
    let out_data_heavy_drive = TestHarness::get_audio_data(&outputs[0]);

    // Analyze harmonics

    let left_out_no_drive = out_data_no_drive;
    let left_out_heavy = out_data_heavy_drive;

    let mag_3rd_no_drive = get_magnitude(&left_out_no_drive, 3000.0, sample_rate);
    let mag_5th_no_drive = get_magnitude(&left_out_no_drive, 5000.0, sample_rate);

    let mag_fundamental_heavy = get_magnitude(&left_out_heavy, 1000.0, sample_rate);
    let mag_2nd_heavy = get_magnitude(&left_out_heavy, 2000.0, sample_rate);
    let mag_3rd_heavy = get_magnitude(&left_out_heavy, 3000.0, sample_rate);
    let mag_5th_heavy = get_magnitude(&left_out_heavy, 5000.0, sample_rate);

    // Verify condition 1 & 2:
    // With heavy drive, odd harmonics should be significantly boosted due to symmetrical clipping (squaring the wave)
    assert!(
        mag_3rd_heavy > mag_3rd_no_drive * 5.0,
        "Heavy drive should boost 3rd harmonic significantly (no drive 3rd: {mag_3rd_no_drive}, heavy drive 3rd: {mag_3rd_heavy})"
    );
    assert!(
        mag_5th_heavy > mag_5th_no_drive * 5.0,
        "Heavy drive should boost 5th harmonic significantly (no drive 5th: {mag_5th_no_drive}, heavy drive 5th: {mag_5th_heavy})"
    );

    // Symmetrical clipping should not introduce significant even harmonics
    assert!(
        mag_2nd_heavy < mag_fundamental_heavy * 0.05,
        "Symmetrical clipping should not produce strong even harmonics (fundamental: {mag_fundamental_heavy}, 2nd: {mag_2nd_heavy})"
    );

    // 3. Test mix parameter (dry signal only)
    node.drive = 1.0;
    node.mix = 0.0;
    // Warm up so mix_smoother converges from 1.0 to 0.0
    for _ in 0..50 {
        let warmup = harness.create_audio(&vec![0.0f32; 64], 1);
        let batch = tonband::graph::DataBatch::new(vec![warmup]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx);
    }
    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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
    let out_data_dry = TestHarness::get_audio_data(&outputs[0]);

    // If mix is 0 with 2x minimum-phase IIR oversampling, the phase-matched dry path
    // preserves unity fundamental gain with zero harmonic distortion (non-integer allpass group delay).
    let mag_dry_fundamental = get_magnitude(&out_data_dry, 1000.0, sample_rate);
    let mag_dry_2nd = get_magnitude(&out_data_dry, 2000.0, sample_rate);
    let mag_dry_3rd = get_magnitude(&out_data_dry, 3000.0, sample_rate);
    let mag_dry_5th = get_magnitude(&out_data_dry, 5000.0, sample_rate);
    assert!(
        (mag_dry_fundamental - 1.0).abs() < 0.02,
        "Oversampled dry output should preserve 1kHz unity gain (got {mag_dry_fundamental})"
    );
    assert!(
        mag_dry_2nd < 0.005 && mag_dry_3rd < 0.005 && mag_dry_5th < 0.005,
        "Oversampled dry output should have zero distortion harmonics (2nd={mag_dry_2nd}, 3rd={mag_dry_3rd}, 5th={mag_dry_5th})"
    );

    // With oversampling disabled and mix = 0, output must match input sample-for-sample.
    node.oversample = 0.0;
    let audio_in_direct = harness.create_audio(&input_data, 1);
    let outputs_direct = {
        let batch = tonband::graph::DataBatch::new(vec![audio_in_direct]);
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
    let out_data_direct = TestHarness::get_audio_data(&outputs_direct[0]);
    for (i, &in_sample) in input_data.iter().enumerate() {
        let out_sample = out_data_direct[i];
        assert!(
            (in_sample - out_sample).abs() < 1e-4,
            "Direct dry output should match input at index {i} ({in_sample} vs {out_sample})"
        );
    }
}

#[test]
fn test_distortion_gain() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);
    let mut node = DistortionNode {
        drive: 0.0,
        mix: 1.0,
        gain: 0.5,
        ..Default::default()
    };
    // Warm up so smoothers converge from defaults to target values (drive 0.5->0.0)
    for _ in 0..50 {
        let warmup = harness.create_audio(&vec![0.0f32; 64], 1);
        let batch = tonband::graph::DataBatch::new(vec![warmup]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx);
    }

    let frames = 100;
    let input_data = vec![0.5; frames];
    let audio_in = harness.create_audio(&input_data, 1);
    let inputs = vec![audio_in];
    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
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

    node.reset_impl();
    node.gain = 1.0;
    node.reset_impl();
    let audio_in2 = harness.create_audio(&input_data, 1);
    let inputs2 = vec![audio_in2];
    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(inputs2);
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
    let out_data2 = TestHarness::get_audio_data(&outputs2[0]);

    for (o1, o2) in out_data.iter().zip(out_data2.iter()) {
        assert!(
            (o1 - o2 * 0.5).abs() < 1e-5,
            "Output gain scaling is incorrect"
        );
    }
}
