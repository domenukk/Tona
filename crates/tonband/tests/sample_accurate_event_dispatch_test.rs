#![cfg(feature = "std")]
extern crate alloc;

use alloc::{boxed::Box, string::String, vec, vec::Vec};

use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    events::{EventKind, UnifiedEvent},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
};

#[derive(Debug)]
struct ParamOutputNode {
    value: f32,
}

impl GraphNode for ParamOutputNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("ParamOutput"),
            inputs: Vec::new(),
            outputs: vec![PortDefinition {
                name: String::from("out"),
                data_types: vec![DataType::Audio],
                documentation: String::new(),
                required: PortType::Mandatory,
                group: None,
                group_index: None,
            }],
        }
    }
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        println!(
            "process_buffer called with frames={}, value={}",
            frames, self.value
        );
        let mut audio_buf = pool.get_audio_buffer(frames, 2);
        audio_buf.as_raw_mut().fill(self.value);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(audio_buf));
        batch
    }
    fn set_parameter_fast(&mut self, param_idx: u32, value: f32) {
        println!("set_parameter_fast called param_idx={param_idx}, value={value}");
        if param_idx == 0 {
            self.value = value;
        }
    }
    fn get_parameter_fast(&self, param_idx: u32) -> Option<f32> {
        if param_idx == 0 {
            Some(self.value)
        } else {
            None
        }
    }
    fn is_generator(&self) -> bool {
        true
    }
}

#[test]
fn test_sample_accurate_sub_block_dispatch() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    let node = ParamOutputNode { value: 0.0 };

    tx.send(AudioCommand::SpawnNode(node_id, Box::new(node)))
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

    let dense_id = engine.node_id_to_dense[&node_id];
    engine.unified_event_queue.push(UnifiedEvent {
        timestamp: 128,
        target_node: dense_id,
        note_id: -1,
        key: -1,
        channel: -1,
        kind: EventKind::ParamChange {
            param_idx: 0,
            value: 1.0,
        },
    });

    let mut output = vec![0.0; 256 * 2];
    engine.process(&mut output, None, &rx);

    for i in 0..128 {
        assert_eq!(output[i * 2], 0.0, "Frame {i} should be 0.0 before event");
    }

    assert!(
        output[128 * 2] > 0.5,
        "Frame 128 should be > 0.5 after event"
    );
    assert!(output[255 * 2] > 0.5, "Frame 255 should be > 0.5");
}
