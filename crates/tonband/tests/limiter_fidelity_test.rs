use tonband::modules::limiter::LimiterNode;

mod harness;
use harness::TestHarness;
use proptest::prelude::*;

const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_limiter_fidelity() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut limiter = LimiterNode {
        ceiling: -6.0,
        lookahead_ms: 20.0,
        release: 100.0,
        ..LimiterNode::default()
    };

    let frames = 512;
    let input_data = vec![2.0; frames * 2]; // stereo, +6 dBFS

    let input_val = harness.create_audio(&input_data, 2);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut limiter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(out.len(), 1, "Expected 1 output");
    let out_data = TestHarness::get_audio_data(&out[0]);

    let limit_linear = 10.0f32.powf(-6.0 / 20.0); // approx 0.501
    for &s in &out_data {
        assert!(s.abs() <= limit_linear + 1e-5, "Hard ceiling violated: {s}");
    }
}

#[test]
fn test_limiter_lookahead() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut limiter = LimiterNode {
        ceiling: -6.0,
        lookahead_ms: 5.0,
        ..LimiterNode::default()
    };

    let lookahead_samples = (5.0 * 0.001 * SAMPLE_RATE) as usize;
    let frames = 1024;

    let mut input_data = vec![0.0; frames * 2];

    // Fill with low level signal first
    for i in 0..512 {
        for ch in 0..2 {
            input_data[i * 2 + ch] = 0.2; // -14 dBFS
        }
    }
    // Sudden peak at sample 512
    for i in 512..1024 {
        for ch in 0..2 {
            input_data[i * 2 + ch] = 2.0; // +6 dBFS
        }
    }

    let input_val = harness.create_audio(&input_data, 2);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut limiter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(out.len(), 1, "Expected 1 output");
    let out_data = TestHarness::get_audio_data(&out[0]);

    let limit_linear = 10.0f32.powf(-6.0 / 20.0);

    // The peak arrives at output at 512 + lookahead_samples
    let peak_output_idx = 512 + lookahead_samples;

    // At this point, output should be close to ceiling
    assert!(
        out_data[peak_output_idx * 2].abs() <= limit_linear + 1e-2,
        "Expected peak to be limited to ceiling at output. Got {}",
        out_data[peak_output_idx * 2]
    );

    // Check lookahead: gain reduction should have started BEFORE the peak arrives at output.
    let check_idx = peak_output_idx - 10;
    assert!(
        out_data[check_idx * 2].abs() < 0.2,
        "Lookahead failed: expected gain reduction before peak at output. Got {}",
        out_data[check_idx * 2]
    );
}

#[test]
fn test_limiter_release() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut limiter = LimiterNode {
        ceiling: -6.0,
        release: 10.0,
        ..LimiterNode::default()
    };

    let frames = 2048;
    let mut input_data = vec![0.0; frames * 2];

    // Peak at the beginning
    for i in 0..100 {
        for ch in 0..2 {
            input_data[i * 2 + ch] = 2.0;
        }
    }
    // Silence (or low signal) afterwards
    for i in 100..2048 {
        for ch in 0..2 {
            input_data[i * 2 + ch] = 0.1; // low signal to observe recovery
        }
    }

    let input_val = harness.create_audio(&input_data, 2);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut limiter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(out.len(), 1, "Expected 1 output");
    let out_data = TestHarness::get_audio_data(&out[0]);

    let early_idx = 200;
    let late_idx = 1500;

    let early_output = out_data[early_idx * 2].abs();
    let late_output = out_data[late_idx * 2].abs();

    assert!(
        late_output > early_output,
        "Release failed: expected recovery over time. Early: {early_output}, Late: {late_output}"
    );

    assert!(
        late_output <= 0.1 + 1e-5,
        "Output exceeded input during release"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]
    #[test]
    fn test_limiter_ceiling_breach_proptest(
        ceiling in -24.0f32..-0.1f32,
        lookahead_ms in 15.0f32..50.0f32,
        release in 10.0f32..500.0f32,
        input_samples in proptest::collection::vec(-5.0f32..5.0f32, 1024),
    ) {
        let mut harness = TestHarness::new()
            .with_sample_rate(SAMPLE_RATE)
            .with_channels(2);

        let mut limiter = LimiterNode {
            ceiling,
            lookahead_ms,
            release,
            ..LimiterNode::default()
        };

        let frames = 512;
        let input_val = harness.create_audio(&input_samples, 2);
        let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
        let ctx = tonband::graph::ProcessContext { active_take: None,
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
        tonband::graph::GraphNode::process_buffer(&mut limiter, batch, frames, &mut harness.pool, &ctx).into_inner()
    };

        assert_eq!(out.len(), 1, "Expected 1 output");
        let out_data = TestHarness::get_audio_data(&out[0]);

        let limit_linear = 10.0f32.powf(ceiling / 20.0);
        for &s in &out_data {
            assert!(
                s.abs() <= limit_linear + 1e-4,
                "Hard ceiling violated: {s} with ceiling: {ceiling}, lookahead: {lookahead_ms}, release: {release}"
            );
        }
    }
}

#[test]
fn test_limiter_stereo_link() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut limiter = LimiterNode {
        ceiling: -6.0,
        lookahead_ms: 20.0,
        release: 100.0,
        ..LimiterNode::default()
    };

    let frames = 512;
    let mut input_data = vec![0.0; frames * 2];

    // Left channel over-threshold, Right channel silent
    for i in 0..frames {
        input_data[i * 2] = 2.0; // Left: +6 dBFS
        input_data[i * 2 + 1] = 0.0; // Right: silent
    }

    let input_val = harness.create_audio(&input_data, 2);
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![input_val]);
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
            &mut limiter,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(out.len(), 1, "Expected 1 output");
    let out_data = TestHarness::get_audio_data(&out[0]);

    let limit_linear = 10.0f32.powf(-6.0 / 20.0);

    for i in 0..frames {
        let left = out_data[i * 2];
        let right = out_data[i * 2 + 1];

        assert!(
            left.abs() <= limit_linear + 1e-5,
            "Left channel ceiling violated: {left}"
        );
        assert_eq!(
            right, 0.0,
            "Right channel should remain silent, got {right}"
        );
    }

    // Verify that gain reduction was applied (less than 1.0)
    assert!(
        limiter.current_gr < 1.0,
        "Expected gain reduction to be applied, got {}",
        limiter.current_gr
    );
}
