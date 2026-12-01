mod harness;

use harness::TestHarness;
use tonband::{graph::GraphNode, modules::reverb::ReverbNode};

#[test]
fn test_reverb_keeps_reverbing_after_input_stops() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    let mut reverb = ReverbNode::default();

    reverb.set_parameter("mix", harness.create_control(1.0)); // Fully wet
    reverb.set_parameter("decay", harness.create_control(0.8)); // Long decay
    reverb.set_parameter("pre_delay", harness.create_control(0.0));
    reverb.pre_delay = 0.0;

    let frames = 1024;

    // Process block 1: A loud impulse
    let mut input_data = vec![0.0; frames * 2];
    input_data[0] = 1.0;
    input_data[1] = 1.0;
    let input_buf = harness.create_audio(&input_data, 2);

    {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        drop(
            tonband::graph::GraphNode::process_buffer(
                &mut reverb,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner(),
        );
    };

    let mut energies = Vec::new();

    // Now feed silence and verify the reverb keeps going (decay tail)
    for _ in 0..10 {
        let silent_data = vec![0.0; frames * 2];
        let silent_buf = harness.create_audio(&silent_data, 2);

        reverb.pre_delay = 0.0;
        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![silent_buf]);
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
                &mut reverb,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        let out_data = TestHarness::get_audio_data(&outputs[0]);

        let mut sum_sq = 0.0;
        for &sample in &out_data {
            sum_sq += sample * sample;
        }
        let rms = (sum_sq / out_data.len() as f32).sqrt();
        energies.push(rms);

        // Check for decay tail: Must not be silent
        assert!(
            rms > 1e-6,
            "Reverb output became completely silent abruptly. Expected tail."
        );
    }

    // Verify energy is generally decreasing (allow small variance for diffusion bumps)
    for i in 1..energies.len() {
        assert!(
            energies[i] < energies[i - 1] * 1.2,
            "Reverb energy unexpectedly increased too much: {} -> {}",
            energies[i - 1],
            energies[i]
        );
    }

    let first = energies[0];
    let last = energies.last().unwrap();
    assert!(
        last < &first,
        "Reverb tail did not decay. First block RMS: {first}, Last block RMS: {last}"
    );
}

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_spring_reverb_produces_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node.set_parameter("tension", harness.create_control(0.5));
    node.set_parameter("damping", harness.create_control(0.4));
    node.set_parameter("mix", harness.create_control(1.0)); // 100% wet

    let frames = 44_100; // 1 second
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0; // Impulse

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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

    let check_start = (0.05 * SAMPLE_RATE) as usize;
    let check_end = (0.2 * SAMPLE_RATE) as usize;
    let rms: f32 = (out_data[check_start..check_end]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (check_end - check_start) as f32)
        .sqrt();

    assert!(
        rms > 1e-3,
        "Spring reverb should have energy after initial delay: rms={rms}"
    );
}

#[test]
fn test_spring_reverb_feedback_decay() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node.set_parameter("tension", harness.create_control(0.5));
    node.set_parameter("damping", harness.create_control(0.4));
    node.set_parameter("mix", harness.create_control(1.0));

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0;

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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

    let early_start = (0.1 * SAMPLE_RATE) as usize;
    let early_end = (0.3 * SAMPLE_RATE) as usize;
    let late_start = (0.7 * SAMPLE_RATE) as usize;
    let late_end = (0.9 * SAMPLE_RATE) as usize;

    let early_rms: f32 = (out_data[early_start..early_end]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (early_end - early_start) as f32)
        .sqrt();

    let late_rms: f32 = (out_data[late_start..late_end]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (late_end - late_start) as f32)
        .sqrt();

    assert!(
        early_rms > late_rms,
        "Early reverb ({early_rms}) should be louder than late ({late_rms})"
    );
}

#[test]
fn test_spring_reverb_dry_wet_mix() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node.set_parameter("tension", harness.create_control(0.5));
    node.set_parameter("damping", harness.create_control(0.4));
    node.set_parameter("mix", harness.create_control(0.0)); // all dry

    let frames = 4096;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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

    // With smoothing, mix converges from default (0.3) to 0.0 over the block.
    // Check the second half where the smoother has fully converged.
    let start = frames / 2;
    for (i, &val) in out_data.iter().enumerate().skip(start).take(frames - start) {
        assert!(
            (val - input_data[i]).abs() < 0.01,
            "Mix=0 should produce dry signal at frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_spring_reverb_silence_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node.set_parameter("tension", harness.create_control(0.5));
    node.set_parameter("damping", harness.create_control(0.4));
    node.set_parameter("mix", harness.create_control(1.0));

    let frames = 2048;
    let input_data = vec![0.0; frames];

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
            "Silence in should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_spring_reverb_tension_affects_delay_time() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 22_050; // 0.5 seconds
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0;

    // Low tension
    let mut node_low = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };
    node_low.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node_low.set_parameter("tension", harness.create_control(0.0));
    node_low.set_parameter("damping", harness.create_control(0.4));
    node_low.set_parameter("mix", harness.create_control(1.0));

    let in_signal = harness.create_audio(&input_data, 1);
    let out_low = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // High tension
    let mut node_high = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };
    node_high.set_parameter("mode", harness.create_control(1.0)); // Spring Mode
    node_high.set_parameter("tension", harness.create_control(1.0));
    node_high.set_parameter("damping", harness.create_control(0.4));
    node_high.set_parameter("mix", harness.create_control(1.0));

    let in_signal = harness.create_audio(&input_data, 1);
    let out_high = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    let mut diff_sum = 0.0_f32;
    for (&lo, &hi) in out_low.iter().zip(out_high.iter()).take(frames) {
        diff_sum += (lo - hi).abs();
    }
    let avg_diff = diff_sum / frames as f32;
    assert!(
        avg_diff > 1e-4,
        "Different tension should produce different output. Average diff: {avg_diff}"
    );
}

#[test]
fn test_shimmer_produces_reverb_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(2.0)); // Shimmer Mode
    node.set_parameter("decay", harness.create_control(0.7)); // mapped to size
    node.set_parameter("shimmer", harness.create_control(0.5));
    node.set_parameter("mix", harness.create_control(1.0)); // 100% wet

    let frames = 44_100; // 1 second
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0; // Impulse

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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

    let mid_start = frames / 4;
    let mid_end = frames / 2;
    let mid_rms: f32 = (out_data[mid_start..mid_end]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (mid_end - mid_start) as f32)
        .sqrt();

    assert!(
        mid_rms > 1e-4,
        "Reverb tail should have energy in the middle portion: mid_rms={mid_rms}"
    );
}

#[test]
fn test_shimmer_dry_wet_mix() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(2.0)); // Shimmer Mode
    node.set_parameter("decay", harness.create_control(0.7)); // mapped to size
    node.set_parameter("shimmer", harness.create_control(0.5));
    node.set_parameter("mix", harness.create_control(0.0)); // all dry

    let frames = 4096;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
        })
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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

    // With smoothing, mix converges from default (0.3) to 0.0 over the block.
    // Check the second half where the smoother has fully converged.
    let start = frames / 2;
    for (i, &val) in out_data.iter().enumerate().skip(start).take(frames - start) {
        assert!(
            (val - input_data[i]).abs() < 0.01,
            "Mix=0 should produce dry signal at frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_shimmer_silence_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut node = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };

    node.set_parameter("mode", harness.create_control(2.0)); // Shimmer Mode
    node.set_parameter("decay", harness.create_control(0.7)); // mapped to size
    node.set_parameter("shimmer", harness.create_control(0.5));
    node.set_parameter("mix", harness.create_control(1.0));

    let frames = 2048;
    let input_data = vec![0.0; frames];

    let in_signal = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
            "Silence in should produce silence at frame {i}, got {val}"
        );
    }
}

#[test]
fn test_shimmer_larger_size_longer_tail() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    input_data[0] = 1.0;

    // Small size
    let mut node_small = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };
    node_small.set_parameter("mode", harness.create_control(2.0)); // Shimmer Mode
    node_small.set_parameter("decay", harness.create_control(0.1)); // mapped to size
    node_small.set_parameter("shimmer", harness.create_control(0.3));
    node_small.set_parameter("mix", harness.create_control(1.0));

    let in_signal = harness.create_audio(&input_data, 1);
    let out_small = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
                &mut node_small,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Large size
    let mut node_large = ReverbNode {
        sample_rate: SAMPLE_RATE,
        ..ReverbNode::default()
    };
    node_large.set_parameter("mode", harness.create_control(2.0)); // Shimmer Mode
    node_large.set_parameter("decay", harness.create_control(1.0)); // mapped to size
    node_large.set_parameter("shimmer", harness.create_control(0.3));
    node_large.set_parameter("mix", harness.create_control(1.0));

    let in_signal = harness.create_audio(&input_data, 1);
    let out_large = TestHarness::get_audio_data(
        &{
            let batch = tonband::graph::DataBatch::new(vec![in_signal]);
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
                &mut node_large,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    let last_quarter_start = frames * 3 / 4;
    let rms_small: f32 = (out_small[last_quarter_start..]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (frames - last_quarter_start) as f32)
        .sqrt();

    let rms_large: f32 = (out_large[last_quarter_start..]
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        / (frames - last_quarter_start) as f32)
        .sqrt();

    assert!(
        rms_large > rms_small,
        "Larger size should have more tail energy. Small={rms_small}, Large={rms_large}"
    );
}
