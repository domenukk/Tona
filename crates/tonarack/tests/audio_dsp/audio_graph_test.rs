#[cfg(test)]
mod tests {

    use audio_engine::graph::ExecutionUnit;
    use bevy::prelude::*;
    use crossbeam_channel::unbounded;
    use tonarack::audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeDefinition, NodeId, PortDefinition},
    };

    // --- Mock Nodes ---

    // Outputs a constant value
    #[derive(Debug)]
    struct DcNode(f32);
    impl GraphNode for DcNode {
        audio_engine::impl_graph_node_as_any!();
        fn definition(&self) -> tonarack::audio::graph::NodeDefinition {
            NodeDefinition {
                name: "AudioGraphTest".into(),
                inputs: vec![],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![tonarack::audio::graph::DataType::Audio],
                    tonarack::audio::graph::PortType::Optional,
                    "Output",
                )],
            }
        }
        fn process_buffer(
            &mut self,
            mut inputs: tonarack::audio::graph::DataBatch,
            frames: usize,
            pool: &mut tonarack::audio::graph::AudioBufferPool,
            context: &tonarack::audio::graph::ProcessContext,
        ) -> tonarack::audio::graph::DataBatch {
            use tonarack::audio::graph::DataValue;
            // Recycle inputs
            inputs.clear(pool);
            // Return Audio containing constant
            let buf = vec![self.0; frames * context.channels];
            let audio_buf = audio_engine::graph::AudioBufferPool::audio_from(buf, context.channels);
            inputs.push(DataValue::Audio(audio_buf));
            inputs
        }
        fn is_generator(&self) -> bool {
            true
        }
    }

    // Adds all inputs.
    #[derive(Debug)]
    struct AdderNode;
    impl GraphNode for AdderNode {
        audio_engine::impl_graph_node_as_any!();
        fn definition(&self) -> tonarack::audio::graph::NodeDefinition {
            NodeDefinition {
                name: "AudioGraphTest".into(),
                inputs: vec![
                    PortDefinition::new(
                        "in1",
                        vec![tonarack::audio::graph::DataType::Audio],
                        tonarack::audio::graph::PortType::Optional,
                        "Input 1",
                    ),
                    PortDefinition::new(
                        "in2",
                        vec![tonarack::audio::graph::DataType::Audio],
                        tonarack::audio::graph::PortType::Optional,
                        "Input 2",
                    ),
                    PortDefinition::new(
                        "in",
                        vec![tonarack::audio::graph::DataType::Audio],
                        tonarack::audio::graph::PortType::Optional,
                        "Input",
                    ),
                ],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![tonarack::audio::graph::DataType::Audio],
                    tonarack::audio::graph::PortType::Optional, // Not required
                    "Output",
                )],
            }
        }
        fn process_buffer(
            &mut self,
            inputs: tonarack::audio::graph::DataBatch,
            frames: usize,
            _pool: &mut tonarack::audio::graph::AudioBufferPool,
            context: &tonarack::audio::graph::ProcessContext,
        ) -> tonarack::audio::graph::DataBatch {
            use tonarack::audio::graph::DataValue;

            // Adder: Sum all inputs
            let inputs_vec = inputs.into_inner();
            let mut out = vec![0.0; frames * context.channels];

            for input in &inputs_vec {
                if let DataValue::Audio(buf) = input {
                    let len = out.len().min(buf.as_raw().len());
                    for (o, x) in out.iter_mut().take(len).zip(buf.as_raw().iter()) {
                        *o += *x;
                    }
                }
            }

            let audio_out =
                audio_engine::graph::AudioBufferPool::audio_from(out.clone(), context.channels);
            println!("Adder output: {}", out[0]);

            // Return new batch with sum
            tonarack::audio::graph::DataBatch::new(vec![DataValue::Audio(audio_out)])
        }
        fn is_generator(&self) -> bool {
            true
        }
    }

    // Pass-through node to test chaining
    #[derive(Debug)]
    struct PassthroughNode;
    impl GraphNode for PassthroughNode {
        audio_engine::impl_graph_node_as_any!();
        fn definition(&self) -> tonarack::audio::graph::NodeDefinition {
            NodeDefinition {
                name: "AudioGraphTest".into(),
                inputs: vec![PortDefinition::new(
                    "in",
                    vec![tonarack::audio::graph::DataType::Audio],
                    tonarack::audio::graph::PortType::Optional,
                    "Input",
                )],
                outputs: vec![PortDefinition::new(
                    "out",
                    vec![tonarack::audio::graph::DataType::Audio],
                    tonarack::audio::graph::PortType::Optional,
                    "Output",
                )],
            }
        }
        fn process_buffer(
            &mut self,
            inputs: tonarack::audio::graph::DataBatch,
            frames: usize,
            _pool: &mut tonarack::audio::graph::AudioBufferPool,
            context: &tonarack::audio::graph::ProcessContext,
        ) -> tonarack::audio::graph::DataBatch {
            use tonarack::audio::graph::DataValue;
            let mut out = vec![0.0; frames * context.channels];
            for input in inputs.into_inner() {
                if let DataValue::Audio(buf) = input {
                    let len = out.len().min(buf.as_raw().len());
                    out[..len].copy_from_slice(&buf.as_raw()[..len]);
                }
            }
            let audio_buf = audio_engine::graph::AudioBufferPool::audio_from(out, context.channels);
            tonarack::audio::graph::DataBatch::new(vec![DataValue::Audio(audio_buf)])
        }
        fn is_generator(&self) -> bool {
            true
        }
    }

    fn make_wire(src: NodeId, tgt: NodeId, target_port: usize) -> RenderWire {
        RenderWire {
            source: src.into(),
            source_port: 0,
            target: tgt.into(),
            target_port,
            feedback: false,
        }
    }

    #[test]
    fn test_dag_execution() {
        let (tx, rx) = unbounded();
        // Use 2 channels for basic test, but logic now supports N
        let channels = 2;
        let (monitor_tx, _) = unbounded();
        let mut state = AudioThreadState::new(channels, 44100.0).with_monitor(monitor_tx);

        // Graph: DC(0.5) -> Adder -> Output
        //        DC(0.3) -> /
        let node0 = DcNode(0.5);
        let node1 = DcNode(0.3);
        let node2 = AdderNode;

        let id0 = NodeId::new();
        let id1 = NodeId::new();
        let id2 = NodeId::new();

        let definitions = vec![
            (id0.into(), node0.definition()),
            (id1.into(), node1.definition()),
            (id2.into(), node2.definition()),
        ];

        println!("Test Node IDs: ID0={id0:?}, ID1={id1:?}, ID2={id2:?}");

        tx.send(AudioCommand::SpawnNode(id0.into(), Box::new(node0)))
            .unwrap();
        tx.send(AudioCommand::SpawnNode(id1.into(), Box::new(node1)))
            .unwrap();
        tx.send(AudioCommand::SpawnNode(id2.into(), Box::new(node2)))
            .unwrap();

        let wire0 = make_wire(id0, id2, 0); // DC0.5 -> Adder
        let wire1 = make_wire(id1, id2, 1); // DC0.3 -> Adder

        // Topo Order: 0, 1, 2
        tx.send(AudioCommand::UpdateTopology {
            wires: vec![wire0, wire1],
            execution_order: vec![
                vec![
                    ExecutionUnit::Node(id0.into()),
                    ExecutionUnit::Node(id1.into()),
                ],
                vec![ExecutionUnit::Node(id2.into())],
            ],
            definitions,
            modulations: vec![],
        })
        .unwrap();

        tx.send(AudioCommand::SetMasterOutput(Some(id2.into())))
            .unwrap();

        // 1024 frames * 2 channels (Increased from 64 to avoid debug overhead timeout)
        let frames = 1024;
        let mut output = vec![0.0; frames * channels];
        state.process(&mut output, None, &rx);

        // Expect 0.8
        let expected = 0.8;
        assert!(
            (output[0] - expected).abs() < 1e-5,
            "Expected {}, got {}",
            expected,
            output[0]
        );
    }

    #[test]
    fn test_feedback_loop() {
        let (tx, rx) = unbounded();
        let channels = 2;
        let (monitor_tx, _) = unbounded();
        let mut state = AudioThreadState::new(channels, 44100.0).with_monitor(monitor_tx);

        let node0 = DcNode(0.1); // Constant Input
        let node1 = AdderNode; // Node A
        let node2 = PassthroughNode; // Node B (Delay effectively)

        let id0 = NodeId::new();
        let id1 = NodeId::new();
        let id2 = NodeId::new();

        let definitions = vec![
            (id0.into(), node0.definition()),
            (id1.into(), node1.definition()),
            (id2.into(), node2.definition()),
        ];

        tx.send(AudioCommand::SpawnNode(id0.into(), Box::new(node0)))
            .unwrap();
        tx.send(AudioCommand::SpawnNode(id1.into(), Box::new(node1)))
            .unwrap();
        tx.send(AudioCommand::SpawnNode(id2.into(), Box::new(node2)))
            .unwrap();

        // Wires
        let w_src = make_wire(id0, id1, 0); // DC -> A
        let w_fwd = make_wire(id1, id2, 0); // A -> B

        // B -> A (Feedback)
        let mut w_back = make_wire(id2, id1, 1);
        w_back.feedback = true; // IMPORTANT: Manually mark as feedback for this low-level test

        tx.send(AudioCommand::UpdateTopology {
            wires: vec![w_src, w_fwd, w_back],
            execution_order: vec![
                vec![ExecutionUnit::Node(id0.into())],
                vec![ExecutionUnit::Node(id1.into())],
                vec![ExecutionUnit::Node(id2.into())],
            ],
            definitions,
            modulations: vec![],
        })
        .unwrap();

        tx.send(AudioCommand::SetMasterOutput(Some(id2.into())))
            .unwrap();

        // Use 1024 frames
        let frames = 1024;
        let mut buf = vec![0.0; frames * channels];

        println!("-- BLOCK 1 --");
        // Block 1
        state.process(&mut buf, None, &rx);
        // A = 0.1 + 0 = 0.1. B = 0.1.
        let expected_1 = 0.1;
        assert!(
            (buf[0] - expected_1).abs() < 1e-4,
            "Block 1: Expected {}, got {}",
            expected_1,
            buf[0]
        );

        println!("-- BLOCK 2 --");
        // Block 2
        buf.fill(0.0);
        state.process(&mut buf, None, &rx);
        // A = 0.1 + 0.1 = 0.2. B = 0.2.
        let expected_2 = 0.2;
        assert!(
            (buf[0] - expected_2).abs() < 1e-4,
            "Block 2: Expected {}, got {}",
            expected_2,
            buf[0]
        );

        // Block 3
        buf.fill(0.0);
        state.process(&mut buf, None, &rx);
        // A = 0.1 + 0.2 = 0.3. B = 0.3.
        let expected_3 = 0.3;
        assert!(
            (buf[0] - expected_3).abs() < 1e-4,
            "Block 3: Expected {}, got {}",
            expected_3,
            buf[0]
        );
    }

    #[test]
    fn test_multichannel_dag() {
        let (tx, rx) = unbounded();
        // Use 4 channels
        let channels = 4;
        let (monitor_tx, _) = unbounded();
        let mut state = AudioThreadState::new(channels, 44100.0).with_monitor(monitor_tx);

        let node0 = DcNode(0.5);
        let node1 = PassthroughNode;

        let id0 = NodeId::new();
        let id1 = NodeId::new();

        let definitions = vec![
            (id0.into(), node0.definition()),
            (id1.into(), node1.definition()),
        ];

        tx.send(AudioCommand::SpawnNode(id0.into(), Box::new(node0)))
            .unwrap();
        tx.send(AudioCommand::SpawnNode(id1.into(), Box::new(node1)))
            .unwrap();

        let wire0 = make_wire(id0, id1, 0);

        tx.send(AudioCommand::UpdateTopology {
            wires: vec![wire0],
            execution_order: vec![
                vec![ExecutionUnit::Node(id0.into())],
                vec![ExecutionUnit::Node(id1.into())],
            ],
            definitions,
            modulations: vec![],
        })
        .unwrap();

        tx.send(AudioCommand::SetMasterOutput(Some(id1.into())))
            .unwrap();

        // 1024 frames * 4 channels
        let frames = 1024;
        let mut output = vec![0.0; frames * channels];
        state.process(&mut output, None, &rx);

        // Verify all channels have data
        for (i, val) in output.iter().enumerate() {
            let expected = 0.5;
            assert!(
                (val - expected).abs() < 1e-5,
                "Expected {expected} at index {i}, got {val}"
            );
        }
    }
}
