use tonband::{fast_math::fast_exp, modules::envelope_follower::EnvelopeFollowerNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_envelope_follower_tracking() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);

    let mut follower = EnvelopeFollowerNode::default();

    // Default attack is 0.01s, default release is 0.1s
    let attack_time = 0.01;
    let release_time = 0.1;

    let attack_coeff = 1.0 - fast_exp(-1.0 / (attack_time * sample_rate).max(0.001));
    let release_coeff = 1.0 - fast_exp(-1.0 / (release_time * sample_rate).max(0.001));

    // 1. Process 0.01s (441 frames) of DC signal at 0.5
    let dc_level = 0.5;
    let frames = (attack_time * sample_rate) as usize;
    let input_data = vec![dc_level; frames];
    let input_audio = harness.create_audio(&input_data, 1);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_audio]);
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
            &mut follower,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let output_audio = &outputs[0];

    let output_data = TestHarness::get_audio_data(output_audio);
    assert_eq!(output_data.len(), frames);

    let final_level_after_attack = output_data[frames - 1];

    // Calculate expected theoretical envelope level taking fast_exp into account
    let mut expected = 0.0;
    for _ in 0..frames {
        expected += (dc_level - expected) * attack_coeff;
    }

    assert!(
        (final_level_after_attack - expected).abs() < 0.001,
        "Level after attack should be approx {expected}, got {final_level_after_attack}"
    );

    // 2. Process another 0.1s (4410 frames) of DC signal at 0.5 to reach steady state
    let frames_steady = 4410;
    let input_data_steady = vec![dc_level; frames_steady];
    let input_audio_steady = harness.create_audio(&input_data_steady, 1);

    let outputs_steady = {
        let batch = tonband::graph::DataBatch::new(vec![input_audio_steady]);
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
            &mut follower,
            batch,
            frames_steady,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let output_data_steady = TestHarness::get_audio_data(&outputs_steady[0]);
    let final_steady_level = output_data_steady[frames_steady - 1];

    assert!(
        (final_steady_level - dc_level).abs() < 0.01,
        "Level should reach near {dc_level}, got {final_steady_level}"
    );

    // 3. Process silence for release time (0.1s = 4410 frames)
    let frames_release = (release_time * sample_rate) as usize;
    let input_data_release = vec![0.0; frames_release];
    let input_audio_release = harness.create_audio(&input_data_release, 1);

    // Calculate expected release from the steady level
    let mut expected_release_val = final_steady_level;
    for _ in 0..frames_release {
        expected_release_val += (0.0 - expected_release_val) * release_coeff;
    }

    let outputs_release = {
        let batch = tonband::graph::DataBatch::new(vec![input_audio_release]);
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
            &mut follower,
            batch,
            frames_release,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let output_data_release = TestHarness::get_audio_data(&outputs_release[0]);
    let final_level_after_release = output_data_release[frames_release - 1];

    assert!(
        (final_level_after_release - expected_release_val).abs() < 0.001,
        "Level after release should be approx {expected_release_val}, got {final_level_after_release}"
    );
}
