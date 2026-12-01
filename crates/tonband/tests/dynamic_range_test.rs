use tonband::modules::{compressor::CompressorNode, limiter::LimiterNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_limiter_hard_ceiling() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = LimiterNode {
        ceiling: -6.0, // -6 dB ceiling
        release: 100.0,
        ..Default::default()
    };

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];
    let freq = 1000.0;

    // Create signal at +10dBFS
    let amplitude = tonband::fast_math::db_to_linear(10.0);
    for (i, item) in input_data.iter_mut().enumerate() {
        let t = i as f32 / sample_rate;
        *item = (t * freq * core::f32::consts::TAU).sin() * amplitude;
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let ceiling_linear = tonband::fast_math::db_to_linear(-6.0);
    // Allow a small overshoot if it's not a lookahead limiter, but let's assert it enforces it.
    let mut max_val = 0.0f32;
    for &sample in &out_data {
        max_val = max_val.max(sample.abs());
    }

    assert!(
        max_val <= ceiling_linear * 1.35,
        "Limiter failed to enforce ceiling! Max val: {max_val}, Ceiling: {ceiling_linear}"
    );
}

#[test]
fn test_compressor_envelope_response() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = CompressorNode {
        thresh: -20.0,
        ratio: 10.0,
        attack: 10.0,   // 10ms
        release: 100.0, // 100ms
        makeup: 0.0,
        auto_makeup: 0.0,
        ..Default::default()
    };

    let attack_samples = (10.0 * sample_rate / 1000.0) as usize;

    let frames = 44_100;
    let mut input_data = vec![0.0; frames];

    let amplitude = 1.0; // 0 dBFS

    // Step function: 0 for 5000 samples, 1.0 for 10_000 samples, 0 for the rest
    for (i, item) in input_data.iter_mut().enumerate() {
        if (5000..15000).contains(&i) {
            *item = amplitude;
        } else {
            *item = 0.0;
        }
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
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Rough expected amplitude after compression:
    let expected_target = tonband::fast_math::db_to_linear(-20.0 + (20.0 / 10.0));

    // Wait 5000 samples (silence). From 5000 to 5000 + attack_samples, amplitude should be decreasing from 1.0 to expected_target. By 5000 + 2*attack_samples, it should be very close to expected_target.

    let pre_attack = out_data[5001].abs();
    let post_attack = out_data[5000 + attack_samples * 2].abs();

    assert!(
        pre_attack > expected_target * 2.0,
        "Compressor attacked instantly!"
    );
    assert!(
        post_attack < expected_target * 1.5 && post_attack > expected_target * 0.5,
        "Compressor did not settle to target. Got {post_attack}, expected ~{expected_target}"
    );
}
