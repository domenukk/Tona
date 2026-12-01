mod harness;

use harness::TestHarness;
use tonband::modules::distortion::DistortionNode;

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

#[test]
fn test_wavefolder_unity_folds_passthrough() {
    // With folds=1.0 and symmetry=0.0, the fold function receives the input
    // directly. For inputs in [-1, 1], fold(x) = x. So output ≈ input.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 2.0,
        ..DistortionNode::default()
    }; // Wavefolder mode

    // Warm up smoothers so they converge from defaults to test values
    for _ in 0..50 {
        let warmup = harness.create_audio(&vec![0.0f32; 64], 1);
        let batch = tonband::graph::DataBatch::new(vec![
            warmup,
            harness.create_control(2.0), // mode
            harness.create_control(1.0), // folds
            harness.create_control(1.0), // mix
            harness.create_control(1.0), // gain
            harness.create_control(0.0), // oversample
            harness.create_control(0.5), // tone
            harness.create_control(0.0), // symmetry
            harness.create_control(8.0), // bits
            harness.create_control(1.0), // downsample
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx);
    }

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(2.0);
    let folds = harness.create_control(1.0);
    let mix = harness.create_control(1.0);
    let gain = harness.create_control(1.0);
    let oversample = harness.create_control(0.0);
    let tone = harness.create_control(0.5);
    let symmetry = harness.create_control(0.0);
    let bits = harness.create_control(8.0);
    let downsample = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal, mode_param, folds, mix, gain, oversample, tone, symmetry, bits, downsample,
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
            "Folds=1 should approximately pass through for small signals. Frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_wavefolder_output_bounded() {
    // The fold function clamps to [-1, 1], so output should always be bounded.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 2.0,
        ..DistortionNode::default()
    }; // Wavefolder mode

    // Large amplitude input
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin()
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(2.0);
    let folds = harness.create_control(8.0); // max folds
    let mix = harness.create_control(1.0);
    let gain = harness.create_control(1.0);
    let oversample = harness.create_control(0.0);
    let tone = harness.create_control(0.5);
    let symmetry = harness.create_control(0.0);
    let bits = harness.create_control(8.0);
    let downsample = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal, mode_param, folds, mix, gain, oversample, tone, symmetry, bits, downsample,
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

    for (i, &val) in out_data.iter().enumerate() {
        assert!(
            val.abs() <= 1.25,
            "Wavefolded output should be bounded, got {val} at frame {i}"
        );
    }
}

#[test]
fn test_wavefolder_more_folds_more_harmonics() {
    // Higher fold count should produce more harmonic content (higher RMS of
    // the difference between output and a pure sine).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let freq = 440.0;
    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    // Low folds
    let mut node_low = DistortionNode {
        mode: 2.0,
        ..DistortionNode::default()
    }; // Wavefolder mode
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(2.0);
    let folds = harness.create_control(2.0);
    let mix = harness.create_control(1.0);
    let gain = harness.create_control(1.0);
    let oversample = harness.create_control(0.0);
    let tone = harness.create_control(0.5);
    let symmetry = harness.create_control(0.0);
    let bits = harness.create_control(8.0);
    let downsample = harness.create_control(1.0);
    let out_low = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![
                in_signal, mode_param, folds, mix, gain, oversample, tone, symmetry, bits,
                downsample,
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
            tonband::graph::GraphNode::process_buffer(
                &mut node_low,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // High folds
    let mut node_high = DistortionNode {
        mode: 2.0, // Wavefolder mode
        ..DistortionNode::default()
    };
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param2 = harness.create_control(2.0);
    let folds2 = harness.create_control(8.0);
    let mix2 = harness.create_control(1.0);
    let gain2 = harness.create_control(1.0);
    let oversample2 = harness.create_control(0.0);
    let tone2 = harness.create_control(0.5);
    let symmetry2 = harness.create_control(0.0);
    let bits2 = harness.create_control(8.0);
    let downsample2 = harness.create_control(1.0);
    let out_high = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![
                in_signal,
                mode_param2,
                folds2,
                mix2,
                gain2,
                oversample2,
                tone2,
                symmetry2,
                bits2,
                downsample2,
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
            tonband::graph::GraphNode::process_buffer(
                &mut node_high,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Calculate distortion RMS (difference from input)
    let distortion_rms_low: f32 = (out_low
        .iter()
        .zip(input_data.iter())
        .map(|(o, i)| (o - i).powi(2))
        .sum::<f32>()
        / FRAMES as f32)
        .sqrt();

    let distortion_rms_high: f32 = (out_high
        .iter()
        .zip(input_data.iter())
        .map(|(o, i)| (o - i).powi(2))
        .sum::<f32>()
        / FRAMES as f32)
        .sqrt();

    assert!(
        distortion_rms_high > distortion_rms_low,
        "More folds should produce more distortion. Low={distortion_rms_low}, High={distortion_rms_high}"
    );
}

#[test]
fn test_wavefolder_dry_wet_mix() {
    // With mix=0.0, output should be the dry signal.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = DistortionNode {
        mode: 2.0,
        ..DistortionNode::default()
    }; // Wavefolder mode

    // Warm up so mix_smoother converges from default (1.0) to target (0.0)
    for _ in 0..50 {
        let warmup = harness.create_audio(&vec![0.0f32; 64], 1);
        let batch = tonband::graph::DataBatch::new(vec![
            warmup,
            harness.create_control(2.0), // mode
            harness.create_control(4.0), // folds
            harness.create_control(0.0), // mix = 0
            harness.create_control(1.0), // gain
            harness.create_control(0.0), // oversample
            harness.create_control(0.5), // tone
            harness.create_control(0.0), // symmetry
            harness.create_control(8.0), // bits
            harness.create_control(1.0), // downsample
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx);
    }

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(2.0);
    let folds = harness.create_control(4.0);
    let mix = harness.create_control(0.0); // all dry
    let gain = harness.create_control(1.0);
    let oversample = harness.create_control(0.0);
    let tone = harness.create_control(0.5);
    let symmetry = harness.create_control(0.0);
    let bits = harness.create_control(8.0);
    let downsample = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_signal, mode_param, folds, mix, gain, oversample, tone, symmetry, bits, downsample,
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
            "Mix=0 should output dry signal at frame {i}"
        );
    }
}

#[test]
fn test_wavefolder_symmetry_offset() {
    // Non-zero symmetry should produce asymmetric folding. The output with
    // symmetry=0.5 should differ from symmetry=0.0.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let input_data: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin()
        })
        .collect();

    // Symmetric
    let mut node_sym = DistortionNode {
        mode: 2.0,
        ..DistortionNode::default()
    }; // Wavefolder mode
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param = harness.create_control(2.0);
    let folds = harness.create_control(4.0);
    let mix = harness.create_control(1.0);
    let gain = harness.create_control(1.0);
    let oversample = harness.create_control(0.0);
    let tone = harness.create_control(0.5);
    let symmetry = harness.create_control(0.0);
    let bits = harness.create_control(8.0);
    let downsample = harness.create_control(1.0);
    let out_sym = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![
                in_signal, mode_param, folds, mix, gain, oversample, tone, symmetry, bits,
                downsample,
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
            tonband::graph::GraphNode::process_buffer(
                &mut node_sym,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Asymmetric
    let mut node_asym = DistortionNode {
        mode: 2.0, // Wavefolder mode
        ..DistortionNode::default()
    };
    let in_signal = harness.create_audio(&input_data, 1);
    let mode_param2 = harness.create_control(2.0);
    let folds2 = harness.create_control(4.0);
    let mix2 = harness.create_control(1.0);
    let gain2 = harness.create_control(1.0);
    let oversample2 = harness.create_control(0.0);
    let tone2 = harness.create_control(0.5);
    let symmetry2 = harness.create_control(0.5);
    let bits2 = harness.create_control(8.0);
    let downsample2 = harness.create_control(1.0);
    let out_asym = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![
                in_signal,
                mode_param2,
                folds2,
                mix2,
                gain2,
                oversample2,
                tone2,
                symmetry2,
                bits2,
                downsample2,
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
            tonband::graph::GraphNode::process_buffer(
                &mut node_asym,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    let mut diff_sum = 0.0_f32;
    for (&sym, &asym) in out_sym.iter().zip(out_asym.iter()).take(FRAMES) {
        diff_sum += (sym - asym).abs();
    }
    let avg_diff = diff_sum / FRAMES as f32;
    assert!(
        avg_diff > 0.01,
        "Symmetry offset should change the output. Average difference: {avg_diff}"
    );
}
