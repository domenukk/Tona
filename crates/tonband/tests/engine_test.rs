#[cfg(feature = "std")]
use tonband::graph::NodeId;
use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataType, GraphNode, NodeDefinition, PortDefinition,
        ProcessContext,
    },
};

struct EmptyCommandReceiver;

impl tonband::engine::CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[derive(Debug, Default)]
pub struct MockNode;

impl GraphNode for MockNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "MockNode".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs
    }
}

#[test]
fn test_engine_initialization() {
    let engine = AudioThreadState::new(2, 44_100.0);
    assert_eq!(engine.hardware_channels, 2);
    assert!((engine.sample_rate - 44_100.0).abs() < 1e-5);
}

#[cfg(feature = "std")]
#[test]
fn test_spawn_node() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    tx.send(AudioCommand::SpawnNode(node_id, Box::new(MockNode)))
        .unwrap();

    engine.process_incoming_commands(&rx);

    assert!(engine.node_id_to_dense.contains_key(&node_id));
}

#[cfg(feature = "std")]
#[test]
fn test_despawn_node() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    tx.send(AudioCommand::SpawnNode(node_id, Box::new(MockNode)))
        .unwrap();
    engine.process_incoming_commands(&rx);
    assert!(engine.node_id_to_dense.contains_key(&node_id));

    tx.send(AudioCommand::DespawnNode(node_id)).unwrap();
    engine.process_incoming_commands(&rx);
    assert!(!engine.node_id_to_dense.contains_key(&node_id));
}

#[cfg(feature = "std")]
#[test]
fn test_topology_update() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_a = NodeId::new();
    let node_b = NodeId::new();

    tx.send(AudioCommand::SpawnNode(node_a, Box::new(MockNode)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(node_b, Box::new(MockNode)))
        .unwrap();

    let wires = vec![tonband::commands::RenderWire {
        source: node_a,
        source_port: 0,
        target: node_b,
        target_port: 0,
        feedback: false,
    }];

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires,
        execution_order: vec![
            vec![tonband::graph::ExecutionUnit::Node(node_a)],
            vec![tonband::graph::ExecutionUnit::Node(node_b)],
        ],
        definitions: vec![],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    let mut output = vec![0.0; 256];
    engine.process(&mut output, None, &rx);

    let dense_a = engine.node_id_to_dense.get(&node_a).copied().unwrap();
    let alloc_a = engine.node_allocations[dense_a].as_ref().unwrap();

    assert!(matches!(
        alloc_a.outputs[0],
        tonband::engine::BufferRef::Audio(_)
    ));
}
#[derive(Debug, Default)]
pub struct InputCopyNode;

impl GraphNode for InputCopyNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "InputCopyNode".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut output = pool.get_data_batch(1);
        if let Some(in_buf) = ctx.hardware_input {
            let mut out_buf = pool.get_audio_buffer(frames, in_buf.channels());
            out_buf.as_raw_mut().copy_from_slice(in_buf.as_raw());
            output
                .0
                .as_vec_mut()
                .push(tonband::graph::DataValue::Audio(out_buf));
        } else {
            output.0.as_vec_mut().push(tonband::graph::DataValue::None);
        }
        inputs.return_to_pool(pool);
        output
    }
}

#[derive(Debug, Default)]
pub struct NanGenNode;

impl GraphNode for NanGenNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "NanGenNode".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut output = pool.get_data_batch(1);
        let mut out_buf = pool.get_audio_buffer(frames, ctx.channels);
        for sample in out_buf.as_raw_mut() {
            *sample = f32::NAN;
        }
        output
            .0
            .as_vec_mut()
            .push(tonband::graph::DataValue::Audio(out_buf));
        inputs.return_to_pool(pool);
        output
    }
}

#[cfg(feature = "std")]
#[test]
fn test_signal_flow() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();

    tx.send(AudioCommand::SpawnNode(node_id, Box::new(InputCopyNode)))
        .unwrap();
    tx.send(AudioCommand::SetMasterOutput(Some(node_id)))
        .unwrap();

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![vec![tonband::graph::ExecutionUnit::Node(node_id)]],
        definitions: vec![],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    let mut output = vec![0.0; 256];
    // Use a small value so that the engine's final fast_tanh soft-clip
    // (tanh(x) ≈ x for small x) doesn't distort the passthrough signal.
    let input_val: f32 = 0.01;
    let input = vec![input_val; 256];

    engine.process(&mut output, Some(&input), &rx);

    assert_eq!(output.len(), 256);
    for &sample in &output {
        assert!(
            (sample - input_val).abs() < 1e-4,
            "Expected ≈{input_val}, got {sample}"
        );
    }
}

#[cfg(feature = "std")]
#[test]
fn test_nan_guard() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();

    tx.send(AudioCommand::SpawnNode(node_id, Box::new(NanGenNode)))
        .unwrap();
    tx.send(AudioCommand::SetMasterOutput(Some(node_id)))
        .unwrap();

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![vec![tonband::graph::ExecutionUnit::Node(node_id)]],
        definitions: vec![],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    let mut output = vec![0.0; 256];

    engine.process(&mut output, None, &rx);

    assert_eq!(output.len(), 256);
    for &sample in &output {
        assert!(sample.abs() < 1e-5); // Should be clamped to 0.0
    }
}

#[test]
fn test_engine_process_no_std() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let mut output = vec![0.0; 256];
    let rx = EmptyCommandReceiver;
    engine.process(&mut output, None, &rx);
    assert!(output.iter().all(|&x| x == 0.0));
}

#[cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]
#[test]
fn test_undo_update_param() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let undo_queue = std::sync::Arc::new(tonband::queues::UndoQueue::new());
    engine.undo_queue = Some(undo_queue.clone());

    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    let node = tonband::modules::AmplifierNode::default();
    tx.send(AudioCommand::SpawnNode(node_id, Box::new(node)))
        .unwrap();
    engine.process_incoming_commands(&rx);

    let spawn_action = undo_queue.try_receive();
    assert!(matches!(
        spawn_action,
        Some(tonband::commands::UndoAction::NodeSpawned(_))
    ));

    tx.send(AudioCommand::UpdateParam(
        node_id,
        std::borrow::Cow::Borrowed("gain"),
        0.8,
    ))
    .unwrap();
    engine.process_incoming_commands(&rx);

    let action = undo_queue.try_receive();
    assert!(action.is_some());
    if let Some(tonband::commands::UndoAction::ParamUpdated {
        node_id: id,
        name,
        old_value: old_v,
        ..
    }) = action
    {
        assert_eq!(id, node_id);
        assert_eq!(name, "gain");
        assert!((old_v - 1.0).abs() < 1e-5); // default gain is 1.0
    } else {
        panic!("Expected ParamUpdated action");
    }
}

#[cfg(feature = "std")]
#[test]
fn test_undo_spawn_node() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let undo_queue = std::sync::Arc::new(tonband::queues::UndoQueue::new());
    engine.undo_queue = Some(undo_queue.clone());

    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    tx.send(AudioCommand::SpawnNode(node_id, Box::new(MockNode)))
        .unwrap();
    engine.process_incoming_commands(&rx);
    assert!(engine.node_id_to_dense.contains_key(&node_id));

    let action = undo_queue.try_receive();
    assert!(action.is_some());
    if let Some(tonband::commands::UndoAction::NodeSpawned(id)) = action {
        assert_eq!(id, node_id);
    } else {
        panic!("Expected NodeSpawned action");
    }
}

#[cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]
#[test]
fn test_midi_mapping() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    let node = tonband::modules::AmplifierNode::default();
    tx.send(AudioCommand::SpawnNode(node_id, Box::new(node)))
        .unwrap();
    engine.process_incoming_commands(&rx);

    let mapping = tonband::commands::MidiParameterMapping {
        target_node: node_id,
        target_param: tonband::data_model::arranger::ParameterId::Custom(
            std::borrow::Cow::Borrowed("gain"),
        ),
        min_val: 0.0,
        max_val: 10.0,
    };

    tx.send(AudioCommand::AddMidiMapping {
        binding: tonband::events::MidiBinding::CC(tonband::events::CC {
            channel: 0,
            controller: 10,
        }),
        mapping,
    })
    .unwrap();
    engine.process_incoming_commands(&rx);

    // Inject a MIDI CC message
    let event = tonband::events::MidiEvent::ControlChange {
        channel: 0,
        controller: 10,
        value: 0.5, // Normalized value
    };
    tx.send(AudioCommand::InjectMidi(
        node_id, // Target node doesn't matter for mapping, but we need to send it somewhere
        vec![tonband::events::TimedMidiEvent { timing: 0, event }],
    ))
    .unwrap();

    let mut output = vec![0.0; 256];
    engine.process(&mut output, None, &rx);

    // Check if the parameter was updated
    let dense_id = engine.node_id_to_dense.get(&node_id).copied().unwrap();
    let node = engine.nodes[dense_id].as_ref().unwrap();

    let val = node.get_parameter("gain").unwrap();
    if let tonband::graph::DataValue::Control(f) = val {
        assert!((f - 5.0).abs() < 1e-5); // 0.0 + 0.5 * (10.0 - 0.0)
    } else {
        panic!("Expected control value");
    }
}
