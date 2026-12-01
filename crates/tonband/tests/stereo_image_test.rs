use tonband::modules::stereo_imager::StereoImagerNode;

mod harness;
use harness::TestHarness;

#[test]
fn test_stereo_imager_mid_side_identity() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(2);
    harness.set_playing(true);
    // width = 1.0 means no change (identity)
    let mut node = StereoImagerNode::default();
    node.width = 1.0;

    let frames = 44_100;
    let mut input_data = vec![0.0; frames * 2]; // Interleaved L/R

    // Generate a complex signal: L is 1kHz sine, R is 2kHz sine
    let freq_l = 1000.0;
    let freq_r = 2000.0;
    for i in 0..frames {
        let t = i as f32 / sample_rate;
        input_data[i * 2] = (t * freq_l * core::f32::consts::TAU).sin();
        input_data[i * 2 + 1] = (t * freq_r * core::f32::consts::TAU).sin();
    }

    let audio_in = harness.create_audio(&input_data, 2);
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

    for i in 0..input_data.len() {
        assert!(
            (input_data[i] - out_data[i]).abs() < 1e-5,
            "Stereo imager is not an identity at width 1.0! Diff: {}",
            (input_data[i] - out_data[i]).abs()
        );
    }
}

#[test]
fn test_stereo_imager_mono_collapse() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(2);
    harness.set_playing(true);
    // width = 0.0 means complete mono collapse
    let mut node = StereoImagerNode::default();
    node.width = 0.0;

    let frames = 44_100;
    let mut input_data = vec![0.0; frames * 2]; // Interleaved L/R

    // L is 1, R is -1.
    for i in 0..frames {
        input_data[i * 2] = 1.0;
        input_data[i * 2 + 1] = -1.0;
    }

    let audio_in = harness.create_audio(&input_data, 2);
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

    // When L=1 and R=-1, Mid = (L+R)/2 = 0. Side is collapsed (multiplied by width 0). The output should be 0 for both channels.
    for &val in &out_data {
        assert!(
            val.abs() < 1e-5,
            "Mono collapse of anti-phase signals did not produce silence! Out: {val}"
        );
    }
}
