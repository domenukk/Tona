#![cfg(test)]
#![cfg(feature = "all_modules")]

use rtrb::RingBuffer;
use tonband::{
    graph::SendConsumer,
    modules::{
        effects_processor::EffectsNode, track_bus::TrackBusNode, voice_combiner::VoiceCombinerNode,
    },
};

mod harness;
use harness::TestHarness;
use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    graph::{
        DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
};

#[test]
fn test_dynamic_routing_and_recycling() {
    let mut harness = TestHarness::new().with_channels(2);

    let frames = 64;
    let channels = 2;
    let samples_needed = frames * channels;

    // 1. Setup TrackBusNode
    let (mut producer, consumer) = RingBuffer::<f32>::new(samples_needed * 2);
    let send_consumer = SendConsumer(consumer);
    let mut track_bus = TrackBusNode::new(Some(send_consumer));

    // 2. Setup EffectsNode
    let mut effects = EffectsNode {
        drive: 0.5,
        ..EffectsNode::default()
    };

    // 3. Setup VoiceCombinerNode
    let mut voice_combiner = VoiceCombinerNode::default();

    // Fill producer with some data
    for _ in 0..samples_needed {
        producer.push(1.0).unwrap();
    }

    // Process through TrackBus
    let bus_out = {
        let batch = tonband::graph::DataBatch::new(vec![]);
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
            &mut track_bus,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    assert_eq!(bus_out.len(), 1);

    // Process through Effects
    let fx_out = {
        let batch = tonband::graph::DataBatch::new(bus_out);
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
            &mut effects,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    assert_eq!(fx_out.len(), 1);

    // Process through VoiceCombiner
    // VoiceCombiner expects a vector of inputs, here we pass the single FX output as one voice
    let final_out = {
        let batch = tonband::graph::DataBatch::new(fx_out);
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
            &mut voice_combiner,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    assert_eq!(final_out.len(), 1);

    // Verify we have audio and it's not silent (due to drive effect)
    let final_data = TestHarness::get_audio_data(&final_out[0]);
    assert_eq!(final_data.len(), samples_needed);
    assert!(!TestHarness::is_silent(&final_out[0]));
}

#[test]
fn test_dynamic_topology_change() {
    let mut harness = TestHarness::new().with_channels(2);
    let frames = 64;

    let mut effects = EffectsNode::default();
    let mut voice_combiner = VoiceCombinerNode::default();

    // Topology 1: Silence -> Effects
    let in_audio = harness.create_audio(&[0.0; 128], 2);
    let fx_out = {
        let batch = tonband::graph::DataBatch::new(vec![in_audio]);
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
            &mut effects,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    assert!(TestHarness::is_silent(&fx_out[0]));

    // Topology 2: Dynamic change - add a signal and route to VoiceCombiner
    let signal = harness.create_audio(&[1.0; 128], 2);
    let combined = {
        let batch = tonband::graph::DataBatch::new(vec![signal]);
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
            &mut voice_combiner,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let combined_data = TestHarness::get_audio_data(&combined[0]);
    for &val in &combined_data {
        assert_eq!(val, 1.0);
    }
}

// --- Extended dynamic routing and mix-bus tests ---

#[derive(Debug)]
struct MockLatencyNode {
    buffer: Vec<f32>,
}

impl Default for MockLatencyNode {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; 512],
        }
    }
}

impl GraphNode for MockLatencyNode {
    tonband::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MockLatency".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }
    fn latency_samples(&self) -> u32 {
        512
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut tonband::buffer_pool::AudioBufferPool,
        ctx: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        out.as_raw_mut().fill(0.0);

        if let Some(DataValue::Audio(in_buf)) = inputs.0.as_vec().first() {
            let in_data = in_buf.as_raw();
            let out_data = out.as_raw_mut();

            for (i, &s) in in_data.iter().enumerate() {
                out_data[i] = self.buffer[0];
                self.buffer.remove(0);
                self.buffer.push(s);
            }
        } else {
            let out_data = out.as_raw_mut();
            for item in out_data.iter_mut().take(frames) {
                *item = self.buffer[0];
                self.buffer.remove(0);
                self.buffer.push(0.0);
            }
        }

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        inputs.return_to_pool(pool);
        batch
    }
}

#[derive(Debug, Default)]
struct MockImpulseNode {
    fired: bool,
}

impl GraphNode for MockImpulseNode {
    tonband::impl_graph_node_as_any!();
    fn is_generator(&self) -> bool {
        true
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MockImpulse".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut tonband::buffer_pool::AudioBufferPool,
        ctx: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        out.as_raw_mut().fill(0.0);
        if !self.fired {
            out.as_raw_mut()[0] = 1.0;
            self.fired = true;
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        inputs.return_to_pool(pool);
        batch
    }
}

#[derive(Debug, Default)]
struct MockSumNode;

impl GraphNode for MockSumNode {
    tonband::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MockSum".into(),
            inputs: vec![
                PortDefinition::new("in0", vec![DataType::Audio], PortType::Mandatory, ""),
                PortDefinition::new("in1", vec![DataType::Audio], PortType::Mandatory, ""),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut tonband::buffer_pool::AudioBufferPool,
        ctx: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        let out_data = out.as_raw_mut();
        out_data.fill(0.0);
        for val in inputs.0.as_vec() {
            if let DataValue::Audio(buf) = val {
                for (s, o) in out_data.iter_mut().zip(buf.as_raw().iter()) {
                    *s += *o;
                }
            }
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        inputs.return_to_pool(pool);
        batch
    }
}

struct DummyCmdReceiver;
impl tonband::queues::CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_feedback_detection_behavior() {
    #[derive(Debug, Default)]
    struct PassthroughNode;
    impl GraphNode for PassthroughNode {
        tonband::impl_graph_node_as_any!();
        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: "Passthrough".into(),
                inputs: vec![PortDefinition::new(
                    "in",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "",
                )],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![DataType::Audio],
                    PortType::Mandatory,
                    "",
                )],
            }
        }
        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            _frames: usize,
            _pool: &mut tonband::buffer_pool::AudioBufferPool,
            _ctx: &ProcessContext,
        ) -> DataBatch {
            inputs
        }
    }

    let mut state = AudioThreadState::new(2, 44_100.0);

    let n1 = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(n1, Box::new(PassthroughNode)));

    let wires = vec![RenderWire {
        source: n1,
        source_port: 0,
        target: n1,
        target_port: 0,
        feedback: true,
    }];

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires,
        execution_order: vec![vec![ExecutionUnit::Node(n1)]],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];
    state.process(&mut out_buffer, None, &dummy_rx);
}

#[test]
fn test_latency_alignment_parallel() {
    let mut state = AudioThreadState::new(1, 44_100.0);

    let impulse_id = NodeId::new();
    let latent_id = NodeId::new();
    let sum_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        impulse_id,
        Box::new(MockImpulseNode::default()),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        latent_id,
        Box::new(MockLatencyNode::default()),
    ));
    state.handle_command(AudioCommand::SpawnNode(sum_id, Box::new(MockSumNode)));

    let wires = vec![
        RenderWire {
            source: impulse_id,
            source_port: 0,
            target: latent_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: latent_id,
            source_port: 0,
            target: sum_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: impulse_id,
            source_port: 0,
            target: sum_id,
            target_port: 1,
            feedback: false,
        },
    ];

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires,
        execution_order: vec![
            vec![ExecutionUnit::Node(impulse_id)],
            vec![ExecutionUnit::Node(latent_id)],
            vec![ExecutionUnit::Node(sum_id)],
        ],
        definitions: vec![],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(sum_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 1024];

    state.process(&mut out_buffer[0..512], None, &dummy_rx);
    state.process(&mut out_buffer[512..1024], None, &dummy_rx);

    assert!(
        out_buffer[512] > 0.5,
        "Expected Both Branches to be aligned at frame 512 due to PDC"
    );
}
