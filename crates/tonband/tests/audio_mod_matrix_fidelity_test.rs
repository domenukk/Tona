#![cfg(feature = "all_modules")]

use tonband::{graph::DataValue, modules::audio_mod_matrix::AudioModMatrixNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_audio_mod_matrix_routing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    // Attempt to create the node
    let mut node = AudioModMatrixNode::default();
    let frames = 128;

    // Test basic routing, negative scale, mixing, and multing.

    node.matrix[1][0] = 0.5; // in1 -> out2
    node.matrix[2][1] = -0.5; // in2 -> out3
    node.matrix[3][2] = 0.5; // in3 -> out4
    node.matrix[3][3] = 0.25; // in4 -> out4
    node.matrix[4][4] = 1.0; // in5 -> out5
    node.matrix[5][4] = 2.0; // in5 -> out6

    // Create inputs
    let input_data1 = vec![1.0; frames];
    let in1 = harness.create_audio(&input_data1, 1);

    let input_data2 = vec![1.0; frames];
    let in2 = harness.create_audio(&input_data2, 1);

    let input_data3 = vec![1.0; frames];
    let in3 = harness.create_audio(&input_data3, 1);

    let input_data4 = vec![1.0; frames];
    let in4 = harness.create_audio(&input_data4, 1);

    let input_data5 = vec![1.0; frames];
    let in5 = harness.create_audio(&input_data5, 1);

    let mut inputs = vec![in1, in2, in3, in4, in5];
    for _ in 5..16 {
        inputs.push(DataValue::None);
    }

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

    assert_eq!(outputs.len(), 16);

    // out1 should be silence
    let out1_data = TestHarness::get_audio_data(&outputs[0]);
    assert!(out1_data.iter().all(|&v| v == 0.0), "out1 is not zero");

    // out2 should be in1 * 0.5 = 0.5
    let out2_data = TestHarness::get_audio_data(&outputs[1]);
    assert!(out2_data.iter().all(|&v| v == 0.5), "out2 is not 0.5");

    // out3 should be in2 * -0.5 = -0.5
    let out3_data = TestHarness::get_audio_data(&outputs[2]);
    assert!(out3_data.iter().all(|&v| v == -0.5), "out3 is not -0.5");

    // out4 should be in3 * 0.5 + in4 * 0.25 = 0.75
    let out4_data = TestHarness::get_audio_data(&outputs[3]);
    assert!(out4_data.iter().all(|&v| v == 0.75), "out4 is not 0.75");

    // out5 should be in5 * 1.0 = 1.0
    let out5_data = TestHarness::get_audio_data(&outputs[4]);
    assert!(out5_data.iter().all(|&v| v == 1.0), "out5 is not 1.0");

    // out6 should be in5 * 2.0 = 2.0
    let out6_data = TestHarness::get_audio_data(&outputs[5]);
    assert!(out6_data.iter().all(|&v| v == 2.0), "out6 is not 2.0");

    // Test with silence input (should be skipped/handled efficiently)
    let out7_data = TestHarness::get_audio_data(&outputs[6]);
    assert!(out7_data.iter().all(|&v| v == 0.0), "out7 is not 0.0");
}

#[test]
fn test_audio_rate_modulation_capabilities_natively() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut node = AudioModMatrixNode::default();
    let frames = 128;

    // We configure matrix to pass in1 -> out1 (gain 1.0) and in1 -> out2 (gain -0.5)
    node.matrix[0][0] = 1.0;
    node.matrix[1][0] = -0.5;

    // Create an audio-rate changing signal (a ramp)
    let mut input_data = vec![0.0; frames];
    for (i, item) in input_data.iter_mut().enumerate() {
        *item = (i as f32) / (frames as f32); // Ramp from 0.0 to nearly 1.0
    }

    let in1 = harness.create_audio(&input_data, 1);

    let mut inputs = vec![in1];
    for _ in 1..16 {
        inputs.push(DataValue::None);
    }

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

    let out1_data = TestHarness::get_audio_data(&outputs[0]);
    let out2_data = TestHarness::get_audio_data(&outputs[1]);

    // Verify audio-rate values natively track the per-sample data
    for i in 0..frames {
        assert_eq!(
            out1_data[i], input_data[i],
            "Audio rate data mismatch on out1 at frame {i}"
        );
        assert_eq!(
            out2_data[i],
            input_data[i] * -0.5,
            "Audio rate data mismatch on out2 at frame {i}"
        );
    }
}

#[test]
fn test_audio_mod_matrix_bounds_checking() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut node = AudioModMatrixNode::default();
    let frames = 128;

    // Test matrix inputs beyond bounds. The matrix is 16x16.
    // If we only provide 1 input, the other 15 are padded with DataValue::None.
    let in1 = harness.create_audio(&vec![1.0; frames], 1);
    let mut inputs = vec![in1];
    for _ in 1..32 {
        // Provide 32 inputs, exceeding 16
        inputs.push(DataValue::None);
    }

    // Ensure the node handles more than 16 inputs without panicking.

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
    assert_eq!(outputs.len(), 16); // Should still be 16 outputs
}

#[test]
fn test_audio_mod_matrix_complex_routing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(1);

    let mut node = AudioModMatrixNode::default();
    let frames = 128;

    // A fully dense matrix routing to test stress
    node.matrix[0][0] = 1.0;
    node.matrix[1][0] = 0.5;
    node.matrix[2][0] = 0.25;
    node.matrix[3][0] = 0.125;
    node.matrix[0][1] = -1.0;
    node.matrix[1][1] = -0.5;
    node.matrix[2][1] = -0.25;
    node.matrix[3][1] = -0.125;

    let in1 = harness.create_audio(&vec![1.0; frames], 1);
    let in2 = harness.create_audio(&vec![1.0; frames], 1);

    let mut inputs = vec![in1, in2];
    for _ in 2..16 {
        inputs.push(DataValue::None);
    }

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

    let out1 = TestHarness::get_audio_data(&outputs[0]);
    let out2 = TestHarness::get_audio_data(&outputs[1]);
    let out3 = TestHarness::get_audio_data(&outputs[2]);
    let out4 = TestHarness::get_audio_data(&outputs[3]);

    for i in 0..frames {
        assert_eq!(out1[i], 0.0); // 1.0 - 1.0 = 0.0
        assert_eq!(out2[i], 0.0); // 0.5 - 0.5 = 0.0
        assert_eq!(out3[i], 0.0); // 0.25 - 0.25 = 0.0
        assert_eq!(out4[i], 0.0); // 0.125 - 0.125 = 0.0
    }
}
