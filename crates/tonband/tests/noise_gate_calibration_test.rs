#![cfg(feature = "all_modules")]

mod harness;

use tonband::modules::{noise::NoiseNode, noise_gate::NoiseGateNode};

#[test]
fn test_noise_gate_hysteresis() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let mut node = NoiseGateNode::default();

    // Set short attack and release for quick testing
    let threshold = -60.0;
    let hysteresis = 6.0;
    let attack = 0.1;
    let release = 10.0;

    let frames = 256;

    // 1. Signal above threshold -> Gate should open
    let input_above = vec![0.01; frames]; // -40 dB, above -60 dB
    let in_audio = harness.create_audio(&input_above, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_audio,
            tonband::graph::DataValue::None,
            harness.create_control(threshold),
            harness.create_control(hysteresis),
            harness.create_control(attack),
            harness.create_control(release),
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
    assert!(
        !harness::TestHarness::is_silent(&outputs[0]),
        "Gate should be open for signal above threshold"
    );

    // 2. Signal between threshold (-60 dB) and off-threshold (-66 dB) -> gate stays open
    let input_between = vec![0.0007; frames];
    let in_audio = harness.create_audio(&input_between, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_audio,
            tonband::graph::DataValue::None,
            harness.create_control(threshold),
            harness.create_control(hysteresis),
            harness.create_control(attack),
            harness.create_control(release),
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
    assert!(
        !harness::TestHarness::is_silent(&outputs[0]),
        "Gate should stay open for signal within hysteresis band"
    );

    // 3. Signal below off-threshold (-70 dB) -> gate should close after release
    let input_below = vec![0.0003; frames];
    let mut outputs = vec![];
    for _ in 0..30 {
        let in_audio = harness.create_audio(&input_below, 1);
        outputs = {
            let batch = tonband::graph::DataBatch::new(vec![
                in_audio,
                tonband::graph::DataValue::None,
                harness.create_control(threshold),
                harness.create_control(hysteresis),
                harness.create_control(attack),
                harness.create_control(release),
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
                &mut node,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
    }
    assert!(
        harness::TestHarness::is_silent(&outputs[0]),
        "Gate should close for signal below off-threshold"
    );

    // 4. Signal goes back above threshold -> Gate should open again
    let in_audio = harness.create_audio(&input_above, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_audio,
            tonband::graph::DataValue::None,
            harness.create_control(threshold),
            harness.create_control(hysteresis),
            harness.create_control(attack),
            harness.create_control(release),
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
    assert!(
        !harness::TestHarness::is_silent(&outputs[0]),
        "Gate should reopen for signal above threshold"
    );
}

#[test]
fn test_noise_spectral_distribution() {
    // Helper to calculate average absolute difference between adjacent samples
    fn avg_abs_diff(data: &[f32]) -> f32 {
        let mut diff_sum = 0.0;
        for i in 1..data.len() {
            diff_sum += (data[i] - data[i - 1]).abs();
        }
        diff_sum / (data.len() - 1) as f32
    }

    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 4096; // Use a larger block for better statistics

    // 1. White Noise (color = 0.5)
    let mut white_node = NoiseNode::default();
    white_node.color = 0.5;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(0.5)]);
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
            &mut white_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let white_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let white_diff = avg_abs_diff(&white_data);

    // 2. Red Noise (color = 0.0)
    let mut red_node = NoiseNode::default();
    red_node.color = 0.0;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(0.0)]);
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
            &mut red_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let red_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let red_diff = avg_abs_diff(&red_data);

    // 3. Blue Noise (color = 1.0)
    let mut blue_node = NoiseNode::default();
    blue_node.color = 1.0;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(1.0)]);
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
            &mut blue_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let blue_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let blue_diff = avg_abs_diff(&blue_data);

    println!("White diff: {white_diff}");
    println!("Red diff: {red_diff}");
    println!("Blue diff: {blue_diff}");

    // Assert relationships based on spectral distribution
    assert!(
        red_diff < white_diff,
        "Red noise should be smoother than white noise"
    );
    assert!(
        white_diff < blue_diff,
        "Blue noise should be rougher than white noise"
    );
}

#[test]
fn test_gate_lookahead() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let mut node = NoiseGateNode::default();

    let threshold = -60.0; // ~0.001
    let hysteresis = 0.0;
    let attack = 0.1; // Fast attack
    let release = 10.0;

    let frames = 256;
    let mut input = vec![0.0; frames];
    // Transient starts at sample 128
    for sample in input.iter_mut().take(frames).skip(128) {
        *sample = 0.1; // Well above threshold
    }

    let in_audio = harness.create_audio(&input, 1);
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            in_audio,
            tonband::graph::DataValue::None,
            harness.create_control(threshold),
            harness.create_control(hysteresis),
            harness.create_control(attack),
            harness.create_control(release),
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

    let output_data = harness::TestHarness::get_audio_data(&outputs[0]);

    // Check that output is silent before the transient
    for (i, &sample) in output_data.iter().enumerate().take(128) {
        assert!(
            sample.abs() < 1e-6,
            "Output should be silent before transient at sample {i}"
        );
    }

    // Check that gate opens exactly at the transient (sample 128)
    assert!(
        output_data[128].abs() > 1e-6,
        "Gate should start opening at transient (sample 128)"
    );
}

#[test]
fn test_spectral_precision_zero_crossings() {
    fn count_zero_crossings(data: &[f32]) -> usize {
        let mut count = 0;
        for i in 1..data.len() {
            if data[i] * data[i - 1] < 0.0 {
                count += 1;
            }
        }
        count
    }

    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 4096;

    // 1. White Noise
    let mut white_node = NoiseNode::default();
    white_node.color = 0.5;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(0.5)]);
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
            &mut white_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let white_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let white_crossings = count_zero_crossings(&white_data);

    // 2. Red Noise
    let mut red_node = NoiseNode::default();
    red_node.color = 0.0;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(0.0)]);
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
            &mut red_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let red_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let red_crossings = count_zero_crossings(&red_data);

    // 3. Blue Noise
    let mut blue_node = NoiseNode::default();
    blue_node.color = 1.0;
    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![harness.create_control(1.0)]);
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
            &mut blue_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let blue_data = harness::TestHarness::get_audio_data(&outputs[0]);
    let blue_crossings = count_zero_crossings(&blue_data);

    println!("White crossings: {white_crossings}");
    println!("Red crossings: {red_crossings}");
    println!("Blue crossings: {blue_crossings}");

    // Assert relationships
    assert!(
        red_crossings < white_crossings,
        "Red noise should have fewer zero crossings than white noise"
    );
    assert!(
        white_crossings < blue_crossings,
        "Blue noise should have more zero crossings than white noise"
    );
}
