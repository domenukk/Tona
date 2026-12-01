#![cfg(feature = "all_modules")]

mod harness;

use tonband::modules::cv_out::ControlVoltageOutNode;

#[test]
fn test_cv_out_linear_mapping() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    // Test different input values
    let input_data: Vec<f32> = (0..frames)
        .map(|i| i as f32 / (frames - 1) as f32) // 0.0 to 1.0
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);

    let mut cv_out = ControlVoltageOutNode {
        in_samples: vec![0.0; 8192],
        min_voltage: -5.0,
        max_voltage: 5.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 0.0, // Linear
        ..Default::default()
    };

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
        tonband::graph::GraphNode::process_buffer(
            &mut cv_out,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

    for i in 0..frames {
        let in_val = input_data[i];
        let expected_voltage = -5.0 + (5.0 - -5.0) * in_val;
        let expected_digital = expected_voltage / 10.0;

        assert!(
            (out_data[i] - expected_digital).abs() < 1e-5,
            "Linear failed at {}: expected {}, got {}",
            i,
            expected_digital,
            out_data[i]
        );
    }
}

#[test]
fn test_cv_out_pitch_mapping() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    let input_data: Vec<f32> = (0..frames)
        .map(|i| i as f32 / (frames - 1) as f32)
        .collect();

    let in_signal = harness.create_audio(&input_data, 1);

    let mut cv_out = ControlVoltageOutNode {
        in_samples: vec![0.0; 8192],
        min_voltage: 0.0,
        max_voltage: 10.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 1.0, // PitchToHzVolt
        ..Default::default()
    };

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
        tonband::graph::GraphNode::process_buffer(
            &mut cv_out,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

    for i in 0..frames {
        let in_val = input_data[i];
        let expected_voltage = 10.0 * (f32::exp2(in_val * 10.0) - 1.0) / 1023.0;
        let expected_digital = expected_voltage / 10.0;

        assert!(
            (out_data[i] - expected_digital).abs() < 1e-5,
            "Pitch failed at {}: expected {}, got {}",
            i,
            expected_digital,
            out_data[i]
        );
    }
}

#[test]
fn test_cv_out_frequency_mapping() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    // Test specific frequency mappings that result in known log2 outputs
    let mut input_data = vec![0.0; frames];

    // 440 Hz -> 0V
    let freq1 = 440.0;
    input_data[0] = (freq1 - 20.0) / 19_980.0;

    // 880 Hz -> +1V
    let freq2 = 880.0;
    input_data[1] = (freq2 - 20.0) / 19_980.0;

    // 220 Hz -> -1V
    let freq3 = 220.0;
    input_data[2] = (freq3 - 20.0) / 19_980.0;

    let in_signal = harness.create_audio(&input_data, 1);

    let mut cv_out = ControlVoltageOutNode {
        in_samples: vec![0.0; 8192],
        min_voltage: -5.0,
        max_voltage: 5.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 2.0, // FrequencyToVoltOct
        ..Default::default()
    };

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
        tonband::graph::GraphNode::process_buffer(
            &mut cv_out,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

    // 440 Hz
    assert!(
        (out_data[0] - 0.0).abs() < 1e-5,
        "Freq mapping failed at 440Hz: got {}",
        out_data[0]
    );
    // 880 Hz => 1V => 1.0 / 10.0 = 0.1
    assert!(
        (out_data[1] - 0.1).abs() < 1e-5,
        "Freq mapping failed at 880Hz: got {}",
        out_data[1]
    );
    // 220 Hz => -1V => -1.0 / 10.0 = -0.1
    assert!(
        (out_data[2] - (-0.1)).abs() < 1e-5,
        "Freq mapping failed at 220Hz: got {}",
        out_data[2]
    );
}

#[test]
fn test_cv_out_clamping() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    // Provide values that exceed 0.0-1.0 to test input clamping
    // and values that cause output voltage clamping
    let input_data = vec![-0.5, 1.5, 0.5];
    let in_signal = harness.create_audio(&input_data, 1);

    let mut cv_out = ControlVoltageOutNode {
        in_samples: vec![0.0; 8192],
        min_voltage: -2.0,
        max_voltage: 2.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 0.0, // Linear
        ..Default::default()
    };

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
        tonband::graph::GraphNode::process_buffer(
            &mut cv_out,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

    // Input -0.5 is clamped to 0.0 => Voltage = -2.0 + 4.0 * 0.0 = -2.0 => digital = -0.2
    assert!((out_data[0] - (-0.2)).abs() < 1e-5);

    // Input 1.5 is clamped to 1.0 => Voltage = -2.0 + 4.0 * 1.0 = 2.0 => digital = 0.2
    assert!((out_data[1] - 0.2).abs() < 1e-5);

    // Input 0.5 => Voltage = 0.0 => digital = 0.0
    assert!((out_data[2] - 0.0).abs() < 1e-5);
}

#[test]
fn test_cv_out_interface_clamping() {
    let mut harness = harness::TestHarness::new().with_channels(1);
    let frames = 128;

    // Linear mode, voltage range -15V to 15V, interface max 10V
    let input_data = vec![0.0, 1.0]; // 0.0 -> -15V, 1.0 -> 15V
    let in_signal = harness.create_audio(&input_data, 1);

    let mut cv_out = ControlVoltageOutNode {
        in_samples: vec![0.0; 8192],
        min_voltage: -15.0,
        max_voltage: 15.0,
        interface_max_voltage: 10.0,
        base_frequency: 440.0,
        mode: 0.0, // Linear
        ..Default::default()
    };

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
        tonband::graph::GraphNode::process_buffer(
            &mut cv_out,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

    // -15V / 10V = -1.5 => clamped to -1.0
    assert!((out_data[0] - (-1.0)).abs() < 1e-5);

    // 15V / 10V = 1.5 => clamped to 1.0
    assert!((out_data[1] - 1.0).abs() < 1e-5);
}
