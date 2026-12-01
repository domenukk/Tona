mod harness;

use harness::TestHarness;
use tonband::modules::phaser::PhaserNode;

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_phaser_modifies_signal() {
    // The phaser should modify the input signal when depth > 0.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PhaserNode::default();

    let frames = 4096;
    let freq = 1000.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);
    let rate = harness.create_control(1.0);
    let depth = harness.create_control(1.0);
    let feedback = harness.create_control(0.7);
    let stages = harness.create_control(4.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, rate, depth, feedback, stages]);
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

    // Signal should be modified (not identical to input due to all-pass filtering)
    let mut diff_sum = 0.0_f32;
    for (i, &val) in out_data.iter().enumerate().take(frames) {
        diff_sum += (val - input_data[i]).abs();
    }
    let avg_diff = diff_sum / frames as f32;
    assert!(
        avg_diff > 0.01,
        "Phaser should alter the signal, average difference: {avg_diff}"
    );
}

#[test]
fn test_phaser_preserves_energy() {
    // The phaser uses all-pass filters (which preserve energy) + dry/wet mix.
    // Output energy should be roughly comparable to input.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PhaserNode::default();
    let frames = 8192;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    let input_rms: f32 = (input_data.iter().map(|x| x * x).sum::<f32>() / frames as f32).sqrt();

    let in_signal = harness.create_audio(&input_data, 1);
    let rate = harness.create_control(0.5);
    let depth = harness.create_control(0.5);
    let feedback = harness.create_control(0.3);
    let stages = harness.create_control(4.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, rate, depth, feedback, stages]);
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

    let output_rms: f32 = (out_data.iter().map(|x| x * x).sum::<f32>() / frames as f32).sqrt();

    // With 50/50 mix and no gain, energy should be in the same ballpark.
    // Allow generous range since phaser can cause constructive/destructive interference.
    assert!(
        output_rms > input_rms * 0.1,
        "Output RMS ({output_rms}) should not be near zero compared to input ({input_rms})"
    );
    assert!(
        output_rms < input_rms * 5.0,
        "Output RMS ({output_rms}) should not be wildly larger than input ({input_rms})"
    );
}

#[test]
fn test_phaser_silence_input() {
    // Silence in -> essentially silence out (after initial filter states settle).
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = PhaserNode::default();
    let frames = 2048;
    let input_data = vec![0.0; frames];

    let in_signal = harness.create_audio(&input_data, 1);
    let rate = harness.create_control(1.0);
    let depth = harness.create_control(0.5);
    let feedback = harness.create_control(0.5);
    let stages = harness.create_control(4.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal, rate, depth, feedback, stages]);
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
            "Silence in should produce silence out at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_phaser_different_stage_counts() {
    // Different stage counts should produce different outputs.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 4096;
    let freq = 1000.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
        })
        .collect();

    // Process with 2 stages
    let mut node_2 = PhaserNode::default();
    let in_signal = harness.create_audio(&input_data, 1);
    let rate = harness.create_control(1.0);
    let depth = harness.create_control(0.8);
    let feedback = harness.create_control(0.5);
    let stages = harness.create_control(2.0);
    let out_2 = TestHarness::get_audio_data(
        &{
            let batch =
                tonband::graph::DataBatch::new(vec![in_signal, rate, depth, feedback, stages]);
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
                &mut node_2,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Process with 8 stages
    let mut node_8 = PhaserNode::default();
    let in_signal = harness.create_audio(&input_data, 1);
    let rate = harness.create_control(1.0);
    let depth = harness.create_control(0.8);
    let feedback = harness.create_control(0.5);
    let stages = harness.create_control(8.0);
    let out_8 = TestHarness::get_audio_data(
        &{
            let batch =
                tonband::graph::DataBatch::new(vec![in_signal, rate, depth, feedback, stages]);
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
                &mut node_8,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Outputs should differ
    let mut diff_sum = 0.0_f32;
    for (&a, &b) in out_2.iter().zip(out_8.iter()).take(frames) {
        diff_sum += (a - b).abs();
    }
    let avg_diff = diff_sum / frames as f32;
    assert!(
        avg_diff > 0.001,
        "Different stage counts should produce different outputs, avg diff: {avg_diff}"
    );
}
