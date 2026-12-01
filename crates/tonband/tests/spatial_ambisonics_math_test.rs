#![cfg(test)]
#![cfg(feature = "all_modules")]
use tonband::{
    buffer_pool::AudioBufferPool,
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    graph::{
        DataBatch, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId, PortDefinition,
        PortType, ProcessContext,
    },
    modules::spatial::{AmbisonicsEncodeNode, AtmosNode},
};
mod harness;
use proptest::prelude::*;

// Copy ConstantDcNode from track_routing_test.rs
#[derive(Debug)]
struct ConstantDcNode {
    value: f32,
    is_source: bool,
}

impl GraphNode for ConstantDcNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        self.is_source
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ConstantDcNode".into(),
            inputs: vec![PortDefinition::new(
                "input",
                vec![tonband::graph::DataType::Audio],
                PortType::Optional,
                "",
            )],
            outputs: vec![PortDefinition::new(
                "output",
                vec![tonband::graph::DataType::Audio],
                PortType::Optional,
                "",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, 1);
        out.as_raw_mut().fill(self.value);

        if let (false, Some(DataValue::Audio(in_buf))) = (self.is_source, inputs.get(0)) {
            out.mix_from(in_buf, 1.0).unwrap();
        }

        let mut batch = pool.get_data_batch(1);
        batch.push_with_pool(DataValue::Audio(out), pool);
        batch
    }
}

struct DummyCmdReceiver;

impl tonband::engine::CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

/// Small signal so we stay in the linear region of the master-bus `fast_tanh`.
const TEST_SIGNAL_LEVEL: f32 = 0.001;

#[test]
fn test_ambisonics_encode_default() {
    let mut state = AudioThreadState::new(4, 44_100.0); // 4 channels for WXYZ

    let source_id = NodeId::new();
    let encode_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        source_id,
        Box::new(ConstantDcNode {
            value: TEST_SIGNAL_LEVEL,
            is_source: true,
        }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        encode_id,
        Box::new(AmbisonicsEncodeNode {
            azimuth: 0.0,
            elevation: 0.0,
            ..Default::default()
        }),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![RenderWire {
            source: source_id,
            source_port: 0,
            target: encode_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(source_id)],
            vec![ExecutionUnit::Node(encode_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(encode_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 256]; // 64 frames * 4 channels

    state.process(&mut out_buffer, None, &dummy_rx);

    let sqrt_2 = 2.0f32.sqrt();

    for i in 0..64 {
        let w = out_buffer[i * 4];
        let x = out_buffer[i * 4 + 1];
        let y = out_buffer[i * 4 + 2];
        let z = out_buffer[i * 4 + 3];

        assert!(w > 0.0, "W should be positive, got {w}");

        // Ratios should be precise regardless of global gain scaling
        let x_ratio = x / w;
        let y_ratio = y / w;
        let z_ratio = z / w;

        assert!(
            (x_ratio - sqrt_2).abs() < 1e-4,
            "X/W ratio failed at frame {i}: got {x_ratio}, expected {sqrt_2}"
        );
        assert!(
            (y_ratio - 0.0).abs() < 1e-4,
            "Y/W ratio failed at frame {i}: got {y_ratio}, expected 0.0"
        );
        assert!(
            (z_ratio - 0.0).abs() < 1e-4,
            "Z/W ratio failed at frame {i}: got {z_ratio}, expected 0.0"
        );
    }
}

#[test]
fn test_ambisonics_encode_pi_2() {
    let mut state = AudioThreadState::new(4, 44_100.0);

    let source_id = NodeId::new();
    let encode_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        source_id,
        Box::new(ConstantDcNode {
            value: TEST_SIGNAL_LEVEL,
            is_source: true,
        }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        encode_id,
        Box::new(AmbisonicsEncodeNode {
            azimuth: core::f32::consts::FRAC_PI_2,
            elevation: 0.0,
            ..Default::default()
        }),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![RenderWire {
            source: source_id,
            source_port: 0,
            target: encode_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(source_id)],
            vec![ExecutionUnit::Node(encode_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(encode_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 256];

    state.process(&mut out_buffer, None, &dummy_rx);

    let sqrt_2 = 2.0f32.sqrt();

    for i in 0..64 {
        let w = out_buffer[i * 4];
        let x = out_buffer[i * 4 + 1];
        let y = out_buffer[i * 4 + 2];
        let z = out_buffer[i * 4 + 3];

        assert!(w > 0.0, "W should be positive, got {w}");

        let x_ratio = x / w;
        let y_ratio = y / w;
        let z_ratio = z / w;

        assert!(
            (x_ratio - 0.0).abs() < 1e-4,
            "X/W ratio failed at frame {i}: got {x_ratio}, expected 0.0"
        );
        assert!(
            (y_ratio - sqrt_2).abs() < 1e-4,
            "Y/W ratio failed at frame {i}: got {y_ratio}, expected {sqrt_2}"
        );
        assert!(
            (z_ratio - 0.0).abs() < 1e-4,
            "Z/W ratio failed at frame {i}: got {z_ratio}, expected 0.0"
        );
    }
}

#[test]
fn test_atmos_node_x() {
    let mut state = AudioThreadState::new(4, 44_100.0);

    let source_id = NodeId::new();
    let atmos_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        source_id,
        Box::new(ConstantDcNode {
            value: TEST_SIGNAL_LEVEL,
            is_source: true,
        }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        atmos_id,
        Box::new(AtmosNode {
            x: 1.0,
            y: 0.0,
            z: 0.0,
            ..Default::default()
        }),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![RenderWire {
            source: source_id,
            source_port: 0,
            target: atmos_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(source_id)],
            vec![ExecutionUnit::Node(atmos_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(atmos_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 256];

    state.process(&mut out_buffer, None, &dummy_rx);

    let sqrt_2 = 2.0f32.sqrt();

    for i in 0..64 {
        let w = out_buffer[i * 4];
        let x = out_buffer[i * 4 + 1];
        let y = out_buffer[i * 4 + 2];
        let z = out_buffer[i * 4 + 3];

        assert!(w > 0.0, "W should be positive, got {w}");

        let x_ratio = x / w;
        let y_ratio = y / w;
        let z_ratio = z / w;

        assert!(
            (x_ratio - sqrt_2).abs() < 1e-4,
            "X/W ratio failed at frame {i}: got {x_ratio}, expected {sqrt_2}"
        );
        assert!(
            (y_ratio - 0.0).abs() < 1e-4,
            "Y/W ratio failed at frame {i}: got {y_ratio}, expected 0.0"
        );
        assert!(
            (z_ratio - 0.0).abs() < 1e-4,
            "Z/W ratio failed at frame {i}: got {z_ratio}, expected 0.0"
        );
    }
}

#[test]
fn test_atmos_node_y() {
    let mut state = AudioThreadState::new(4, 44_100.0);

    let source_id = NodeId::new();
    let atmos_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        source_id,
        Box::new(ConstantDcNode {
            value: TEST_SIGNAL_LEVEL,
            is_source: true,
        }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        atmos_id,
        Box::new(AtmosNode {
            x: 0.0,
            y: 1.0,
            z: 0.0,
            ..Default::default()
        }),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![RenderWire {
            source: source_id,
            source_port: 0,
            target: atmos_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(source_id)],
            vec![ExecutionUnit::Node(atmos_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(atmos_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 256];

    state.process(&mut out_buffer, None, &dummy_rx);

    let sqrt_2 = 2.0f32.sqrt();

    for i in 0..64 {
        let w = out_buffer[i * 4];
        let x = out_buffer[i * 4 + 1];
        let y = out_buffer[i * 4 + 2];
        let z = out_buffer[i * 4 + 3];

        assert!(w > 0.0, "W should be positive, got {w}");

        let x_ratio = x / w;
        let y_ratio = y / w;
        let z_ratio = z / w;

        assert!(
            (x_ratio - 0.0).abs() < 1e-4,
            "X/W ratio failed at frame {i}: got {x_ratio}, expected 0.0"
        );
        assert!(
            (y_ratio - sqrt_2).abs() < 1e-4,
            "Y/W ratio failed at frame {i}: got {y_ratio}, expected {sqrt_2}"
        );
        assert!(
            (z_ratio - 0.0).abs() < 1e-4,
            "Z/W ratio failed at frame {i}: got {z_ratio}, expected 0.0"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]
    #[test]
    fn test_spherical_coverage(
        azimuth in 0.0f32..core::f32::consts::TAU,
        elevation in -core::f32::consts::FRAC_PI_2..core::f32::consts::FRAC_PI_2
    ) {
        let mut harness = harness::TestHarness::new().with_channels(4);
        let mut node = AmbisonicsEncodeNode {
            azimuth,
            elevation,
            ..Default::default()
        };
        let input_buf = harness.create_audio(&vec![TEST_SIGNAL_LEVEL; 64], 1);
        let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![input_buf]);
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx).into_inner()
    };

        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

        for i in 0..64 {
            let w = out_data[i * 4];
            let x = out_data[i * 4 + 1];
            let y = out_data[i * 4 + 2];
            let z = out_data[i * 4 + 3];

            let energy = w * w + (x * x + y * y + z * z) / 2.0;
            let expected_energy = 2.0 * TEST_SIGNAL_LEVEL * TEST_SIGNAL_LEVEL;

            assert!(
                (energy - expected_energy).abs() < 1e-5,
                "Energy conservation failed: got {energy}, expected {expected_energy}"
            );
        }
    }
}

#[test]
fn test_gimbal_lock() {
    let mut harness = harness::TestHarness::new().with_channels(4);

    // Test elevation +90 degrees
    for azimuth in [
        0.0,
        core::f32::consts::FRAC_PI_2,
        core::f32::consts::PI,
        3.0 * core::f32::consts::FRAC_PI_2,
    ] {
        let mut node = AmbisonicsEncodeNode {
            azimuth,
            elevation: core::f32::consts::FRAC_PI_2,
            ..Default::default()
        };
        let input_buf = harness.create_audio(&vec![TEST_SIGNAL_LEVEL; 64], 1);
        let outputs = {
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
            tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx)
                .into_inner()
        };
        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

        for i in 0..64 {
            let w = out_data[i * 4];
            let x = out_data[i * 4 + 1];
            let y = out_data[i * 4 + 2];
            let z = out_data[i * 4 + 3];

            let x_ratio = x / w;
            let y_ratio = y / w;
            let z_ratio = z / w;

            assert!(x_ratio.abs() < 1e-4, "X should be 0 at pole, got {x_ratio}");
            assert!(y_ratio.abs() < 1e-4, "Y should be 0 at pole, got {y_ratio}");
            assert!(
                (z_ratio - 2.0f32.sqrt()).abs() < 1e-4,
                "Z should be sqrt(2) at pole, got {z_ratio}"
            );
        }
    }

    // Test elevation -90 degrees
    for azimuth in [
        0.0,
        core::f32::consts::FRAC_PI_2,
        core::f32::consts::PI,
        3.0 * core::f32::consts::FRAC_PI_2,
    ] {
        let mut node = AmbisonicsEncodeNode {
            azimuth,
            elevation: -core::f32::consts::FRAC_PI_2,
            ..Default::default()
        };
        let input_buf = harness.create_audio(&vec![TEST_SIGNAL_LEVEL; 64], 1);
        let outputs = {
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
            tonband::graph::GraphNode::process_buffer(&mut node, batch, 64, &mut harness.pool, &ctx)
                .into_inner()
        };
        let out_data = harness::TestHarness::get_audio_data(&outputs[0]);

        for i in 0..64 {
            let w = out_data[i * 4];
            let x = out_data[i * 4 + 1];
            let y = out_data[i * 4 + 2];
            let z = out_data[i * 4 + 3];

            let x_ratio = x / w;
            let y_ratio = y / w;
            let z_ratio = z / w;

            assert!(x_ratio.abs() < 1e-4, "X should be 0 at pole, got {x_ratio}");
            assert!(y_ratio.abs() < 1e-4, "Y should be 0 at pole, got {y_ratio}");
            assert!(
                (z_ratio + 2.0f32.sqrt()).abs() < 1e-4,
                "Z should be -sqrt(2) at pole, got {z_ratio}"
            );
        }
    }
}
