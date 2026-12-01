mod harness;

use harness::TestHarness;
use tonband::modules::distortion::DistortionNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

/// Compute DFT magnitude at a target frequency.
fn get_magnitude(data: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = data.len();
    let mut real = 0.0_f32;
    let mut imag = 0.0_f32;
    let k = target_freq * n as f32 / sample_rate;
    for (i, &sample) in data.iter().enumerate() {
        let angle = -core::f32::consts::TAU * k * i as f32 / n as f32;
        real += sample * angle.cos();
        imag += sample * angle.sin();
    }
    real.hypot(imag) / (n as f32 / 2.0)
}

#[test]
fn test_overdrive_soft_clipping() {
    // Overdrive should soft-clip: high-amplitude signals are compressed toward
    // ±1.0, never exceeding the soft-clip function x/(1+|x|).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 1.0,
        ..DistortionNode::default()
    }; // Overdrive mode

    // Generate a large sine wave (amplitude 1.0, drive will amplify it)
    let freq = 1000.0;
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    // High drive, full wet, tone = 1.0 (no filtering)
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(1.0);
    let drive_param = harness.create_control(20.0); // max drive
    let mix_param = harness.create_control(1.0);
    let gain_param = harness.create_control(1.0);
    let oversample_param = harness.create_control(0.0);
    let tone_param = harness.create_control(1.0);
    let symmetry_param = harness.create_control(0.0);
    let bits_param = harness.create_control(8.0);
    let downsample_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            mode_param,
            drive_param,
            mix_param,
            gain_param,
            oversample_param,
            tone_param,
            symmetry_param,
            bits_param,
            downsample_param,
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

    // All output samples should be bounded by the soft-clip function.
    // For x/(1+|x|), the maximum output is 1.0 as x -> infinity.
    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() <= 1.0 + 1e-6,
            "Soft-clipped output should never exceed 1.0, got {val} at frame {i}"
        );
    }

    // With high drive, the output should be significantly non-zero
    // (the signal is being driven hard).
    let max_output = out_data.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
    assert!(
        max_output > 0.5,
        "High-drive output should have significant amplitude, got max={max_output}"
    );
}

#[test]
fn test_overdrive_generates_harmonics() {
    // Soft clipping generates odd harmonics. Drive a 1kHz sine and check
    // that 3kHz and 5kHz harmonics appear in the output.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 1.0,
        ..DistortionNode::default()
    }; // Overdrive mode
    let freq = 1000.0;
    let frames = 44_100; // 1 second for good frequency resolution
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    // Heavy drive
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(1.0);
    let drive_param = harness.create_control(10.0);
    let mix_param = harness.create_control(1.0);
    let gain_param = harness.create_control(1.0);
    let oversample_param = harness.create_control(0.0);
    let tone_param = harness.create_control(1.0);
    let symmetry_param = harness.create_control(0.0);
    let bits_param = harness.create_control(8.0);
    let downsample_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            mode_param,
            drive_param,
            mix_param,
            gain_param,
            oversample_param,
            tone_param,
            symmetry_param,
            bits_param,
            downsample_param,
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

    let mag_fundamental = get_magnitude(&out_data, freq, SAMPLE_RATE);
    let mag_3rd = get_magnitude(&out_data, 3000.0, SAMPLE_RATE);

    assert!(
        mag_fundamental > 0.1,
        "Fundamental should be present: {mag_fundamental}"
    );
    assert!(
        mag_3rd > 0.01,
        "3rd harmonic should be present with distortion: {mag_3rd}"
    );
    assert!(
        mag_3rd > mag_fundamental * 0.01,
        "3rd harmonic ({mag_3rd}) should be non-trivial relative to fundamental ({mag_fundamental})"
    );
}

#[test]
fn test_overdrive_dry_wet_mix() {
    // With mix=0.0, output should be identical to input (dry only).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 1.0,
        ..DistortionNode::default()
    }; // Overdrive mode

    // Warm up the node so mix_smoother converges from default (1.0) to target (0.0)
    for _ in 0..50 {
        let warmup_harness = TestHarness::new()
            .with_sample_rate(SAMPLE_RATE)
            .with_channels(1);
        let warmup_signal = warmup_harness.create_audio(&vec![0.0f32; 64], 1);
        let batch = tonband::graph::DataBatch::new(vec![
            warmup_signal,
            warmup_harness.create_control(1.0),  // mode
            warmup_harness.create_control(10.0), // drive
            warmup_harness.create_control(0.0),  // mix = 0
            warmup_harness.create_control(1.0),  // gain
            warmup_harness.create_control(0.0),  // oversample
            warmup_harness.create_control(0.5),  // tone
            warmup_harness.create_control(0.0),  // symmetry
            warmup_harness.create_control(8.0),  // bits
            warmup_harness.create_control(1.0),  // downsample
        ]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: warmup_harness.sample_rate,
            transport: &warmup_harness.transport,
            delta_time: warmup_harness.delta_time,
            channels: warmup_harness.channels,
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

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(1.0);
    let drive_param = harness.create_control(10.0);
    let mix_param = harness.create_control(0.0); // all dry
    let gain_param = harness.create_control(1.0);
    let oversample_param = harness.create_control(0.0);
    let tone_param = harness.create_control(0.5);
    let symmetry_param = harness.create_control(0.0);
    let bits_param = harness.create_control(8.0);
    let downsample_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            mode_param,
            drive_param,
            mix_param,
            gain_param,
            oversample_param,
            tone_param,
            symmetry_param,
            bits_param,
            downsample_param,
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

    for (i, &val) in out_data.iter().enumerate().take(FRAMES).skip(2) {
        assert!(
            (val - input_data[i]).abs() < 0.08,
            "Mix=0.0 should output dry signal. Frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_overdrive_unity_drive() {
    // With drive=1.0, soft-clip ≈ identity for small inputs — verify output shape matches
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 1.0,
        ..DistortionNode::default()
    }; // Overdrive mode

    // Small amplitude input
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.05
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(1.0);
    let drive_param = harness.create_control(1.0);
    let mix_param = harness.create_control(1.0);
    let gain_param = harness.create_control(1.0);
    let oversample_param = harness.create_control(0.0);
    let tone_param = harness.create_control(1.0);
    let symmetry_param = harness.create_control(0.0);
    let bits_param = harness.create_control(8.0);
    let downsample_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal,
            mode_param,
            drive_param,
            mix_param,
            gain_param,
            oversample_param,
            tone_param,
            symmetry_param,
            bits_param,
            downsample_param,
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

    // Verify output has correct sign correlation with input (soft-clip ≈ identity for small x)
    let settle_start = FRAMES / 4; // Let tone filter settle
    let mut sign_matches = 0;
    let mut total = 0;
    for i in settle_start..FRAMES {
        if input_data[i].abs() > 0.01 {
            total += 1;
            if input_data[i].signum() == out_data[i].signum() {
                sign_matches += 1;
            }
        }
    }
    let match_ratio = sign_matches as f32 / total.max(1) as f32;
    assert!(
        match_ratio > 0.8,
        "Low-drive output should correlate with input sign. Match ratio: {match_ratio}"
    );
}
