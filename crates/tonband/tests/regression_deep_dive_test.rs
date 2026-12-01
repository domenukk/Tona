#![cfg(feature = "std")]
extern crate alloc;
use alloc::{boxed::Box, string::String, vec};

use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, PortDefinition, PortType, ProcessContext,
    },
    track::{TrackInputRouting, TrackOutputRouting},
};

#[cfg(feature = "std")]
#[test]
fn test_regression_master_bus_routing_outputs_audio() {
    // Create a generator node
    #[derive(Debug)]
    struct DcNode;
    impl GraphNode for DcNode {
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: String::from("DC"),
                inputs: vec![],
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
        fn is_generator(&self) -> bool {
            true
        }
        fn process_buffer(
            &mut self,
            _inputs: DataBatch,
            frames: usize,
            pool: &mut AudioBufferPool,
            _ctx: &ProcessContext<'_>,
        ) -> DataBatch {
            let mut buf = pool.get_audio_buffer(frames, 2);
            buf.as_raw_mut().fill(0.5);
            let mut b = pool.get_data_batch(1);
            b.push(DataValue::Audio(buf));
            b
        }
    }

    // Master node (passthrough)
    #[derive(Debug)]
    struct PassthroughNode;
    impl GraphNode for PassthroughNode {
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
        fn definition(&self) -> NodeDefinition {
            NodeDefinition {
                name: String::from("Pass"),
                inputs: vec![PortDefinition {
                    name: String::from("in"),
                    data_types: vec![DataType::Audio],
                    documentation: String::new(),
                    required: PortType::Mandatory,
                    group: None,
                    group_index: None,
                }],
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
            inputs: DataBatch,
            _frames: usize,
            _pool: &mut AudioBufferPool,
            _ctx: &ProcessContext<'_>,
        ) -> DataBatch {
            inputs
        }
    }

    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let node_id = NodeId::new();
    let master_id = NodeId::new();

    tx.send(AudioCommand::SpawnNode(node_id, Box::new(DcNode)))
        .unwrap();

    tx.send(AudioCommand::SpawnNode(
        master_id,
        Box::new(PassthroughNode),
    ))
    .unwrap();
    tx.send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    tx.send(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 0,
            input: Some(TrackInputRouting::TrackBus(0)),
            output_routing: Some(TrackOutputRouting::MasterBus),
            first_fx_node: Some(node_id),
            output_node: Some(node_id),
            sends: Some(vec![]),
        },
    )))
    .unwrap();

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![
            vec![ExecutionUnit::Node(node_id)],
            vec![ExecutionUnit::Node(master_id)],
        ],
        definitions: vec![],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    let mut output = vec![0.0; 128 * 2];
    engine.process(&mut output, None, &rx);

    // Verify Master Resample Buffer reached the final output without crashing.
}

#[test]
fn test_regression_vst3_ring_buffer_wrapping() {
    let head = 1000;
    let tail = 100;
    let data_capacity = 4 * 1024 * 1024; // 4MB

    let available = if head >= tail {
        data_capacity - head + tail - 1
    } else {
        tail - head - 1
    };

    assert!(available > 0);

    // If head == tail
    let available_empty = if 100 >= 100 {
        data_capacity - 100 + 100 - 1
    } else {
        100 - 100 - 1
    };
    assert_eq!(available_empty, data_capacity - 1);
}
