#![cfg(feature = "all_modules")]

mod harness;

use harness::TestHarness;
use tonband::modules::mod_effect::ModEffectNode;

const SAMPLE_RATE: f32 = 44_100.0;

/// Create a `ModEffectNode` with the given sample rate and optional overrides.
/// Uses `Default::default()` then sets fields because the struct has private fields
/// that prevent struct-init syntax.
fn make_mod_node(
    sample_rate: f32,
    mode: f32,
    time: f32,
    depth: f32,
    rate: f32,
    feedback: f32,
    mix: f32,
) -> ModEffectNode {
    let mut node = ModEffectNode::default();
    node.sample_rate = sample_rate;
    node.mode = mode;
    node.time = time;
    node.depth = depth;
    node.rate = rate;
    node.feedback = feedback;
    node.mix = mix;
    node
}

#[test]
fn test_mod_effect_chorus_modulation() {
    // The mod effect should create a modulated delay, producing a chorus-like
    // effect. The output should differ from the input.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(
        SAMPLE_RATE,
        0.0,
        10.0, // 10ms base delay
        5.0,  // 5ms modulation depth
        1.0,  // 1 Hz LFO
        0.0,
        1.0, // 100% wet
    );

    let frames = 8192;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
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

    // The output should be different from the input (it's a delayed, modulated version).
    let analysis_start = frames / 2; // Let delay buffer fill
    let mut diff_sum = 0.0_f32;
    for i in analysis_start..frames {
        diff_sum += (out_data[i] - input_data[i]).abs();
    }
    let avg_diff = diff_sum / (frames - analysis_start) as f32;
    assert!(
        avg_diff > 0.01,
        "Mod effect should modify the signal. Average difference: {avg_diff}"
    );
}

#[test]
fn test_mod_effect_dry_wet_mix() {
    // With mix=0.0, output should be the dry signal.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 0.0, 10.0, 5.0, 1.0, 0.0, 0.0);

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

    for (i, &val) in out_data.iter().enumerate().take(frames) {
        assert!(
            (val - input_data[i]).abs() < 1e-5,
            "Mix=0 should produce dry signal at frame {i}: got {val}, expected {}",
            input_data[i]
        );
    }
}

#[test]
fn test_mod_effect_feedback_increases_resonance() {
    // Feedback should increase the resonance of the delay. More feedback
    // means more output energy over time after an impulse.
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let frames = 8192;
    let mut input_data = vec![0.0; frames];
    // Short burst at the start
    for (i, item) in input_data.iter_mut().enumerate().take(100) {
        let t = i as f32 / SAMPLE_RATE;
        *item = (t * 1000.0 * core::f32::consts::TAU).sin();
    }

    // No feedback
    let mut node_no_fb = make_mod_node(SAMPLE_RATE, 0.0, 10.0, 5.0, 1.0, 0.0, 1.0);
    let in_signal = harness.create_audio(&input_data, 1);
    let out_no_fb = TestHarness::get_audio_data(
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
                &mut node_no_fb,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // With feedback
    let mut node_fb = make_mod_node(SAMPLE_RATE, 0.0, 10.0, 5.0, 1.0, 0.8, 1.0);
    let in_signal = harness.create_audio(&input_data, 1);
    let out_fb = TestHarness::get_audio_data(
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
                &mut node_fb,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        }[0],
    );

    // Measure energy in the latter half
    let late_start = frames / 2;
    let rms_no_fb: f32 = (out_no_fb[late_start..].iter().map(|x| x * x).sum::<f32>()
        / (frames - late_start) as f32)
        .sqrt();

    let rms_fb: f32 = (out_fb[late_start..].iter().map(|x| x * x).sum::<f32>()
        / (frames - late_start) as f32)
        .sqrt();

    assert!(
        rms_fb > rms_no_fb,
        "Feedback should increase late energy. No FB={rms_no_fb}, With FB={rms_fb}"
    );
}

#[test]
fn test_mod_effect_silence_input() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 0.0, 10.0, 5.0, 1.0, 0.0, 1.0);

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
fn test_mod_effect_vibrato() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 2.0, 10.0, 5.0, 1.0, 0.0, 1.0);

    let frames = 8192;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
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

    let analysis_start = frames / 2;
    let mut diff_sum = 0.0_f32;
    for i in analysis_start..frames {
        diff_sum += (out_data[i] - input_data[i]).abs();
    }
    let avg_diff = diff_sum / (frames - analysis_start) as f32;
    assert!(
        avg_diff > 0.01,
        "Vibrato should modulate pitch, avg difference: {avg_diff}"
    );
}

#[test]
fn test_mod_effect_tremolo() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 3.0, 0.0, 50.0, 10.0, 0.0, 1.0);

    let frames = 8192;
    let input_data = vec![1.0; frames];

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

    let mut max_val = 0.0_f32;
    let mut min_val = 1.0_f32;
    for &val in out_data.iter().take(frames) {
        max_val = max_val.max(val);
        min_val = min_val.min(val);
    }
    assert!(
        max_val > 0.95 && max_val <= 1.0001,
        "Tremolo max should be near 1.0, got {max_val}"
    );
    assert!(
        (-0.0001..0.05).contains(&min_val),
        "Tremolo min should be near 0.0, got {min_val}"
    );
}

#[test]
fn test_mod_effect_auto_pan() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 4.0, 0.0, 50.0, 10.0, 0.0, 1.0);

    let frames = 8192;
    let input_data = vec![1.0; frames * 2];

    let in_signal = harness.create_audio(&input_data, 2);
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

    let mut found_left_high = false;
    let mut found_right_high = false;

    for i in 0..frames {
        let left = out_data[i * 2];
        let right = out_data[i * 2 + 1];
        let total_power = left * left + right * right;
        assert!(
            (total_power - 1.0).abs() < 0.01,
            "AutoPan should maintain equal power: left={left}, right={right}, power={total_power}"
        );

        if left > 0.95 && right < 0.35 {
            found_left_high = true;
        }
        if right > 0.95 && left < 0.35 {
            found_right_high = true;
        }
    }
    assert!(found_left_high, "AutoPan should pan to the left channel");
    assert!(found_right_high, "AutoPan should pan to the right channel");
}

#[test]
fn test_mod_effect_flanger() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    harness.set_playing(true);

    let mut node = make_mod_node(SAMPLE_RATE, 1.0, 2.0, 1.0, 1.0, 0.8, 1.0);

    let frames = 8192;
    let freq = 440.0;
    let input_data: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            (t * freq * core::f32::consts::TAU).sin()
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

    let analysis_start = frames / 2;
    let mut diff_sum = 0.0_f32;
    for i in analysis_start..frames {
        diff_sum += (out_data[i] - input_data[i]).abs();
    }
    let avg_diff = diff_sum / (frames - analysis_start) as f32;
    assert!(
        avg_diff > 0.01,
        "Flanger should modify the signal, avg difference: {avg_diff}"
    );
}
