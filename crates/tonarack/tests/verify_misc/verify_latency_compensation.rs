use audio_engine::graph::ExecutionUnit;
use crossbeam_channel::unbounded;
use tonarack::audio::{
    backend::{AudioCommand, AudioThreadState, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, NodeDefinition, NodeId, PortDefinition,
        ProcessContext,
    },
};

// Mock Node with Latency
#[derive(Debug)]
struct LatencyNode {
    latency: u32,
    buffer: std::collections::VecDeque<f32>,
}

impl LatencyNode {
    fn new(latency: u32) -> Self {
        let mut buffer = std::collections::VecDeque::new();
        // Pre-fill with silence
        for _ in 0..(latency * 2) {
            // Stereo
            buffer.push_back(0.0);
        }
        Self { latency, buffer }
    }
}

impl GraphNode for LatencyNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "VerifyLatencyCompensation".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Input",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Output",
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
        let mut outputs = vec![];
        let inputs = inputs.into_inner();
        let mut out_buf = pool.get_audio_buffer(frames, 2);

        if let Some(DataValue::Audio(in_buf)) = inputs.first() {
            for &sample in in_buf.as_raw() {
                self.buffer.push_back(sample);
            }
        } else {
            // Silence input
            for _ in 0..(frames * 2) {
                self.buffer.push_back(0.0);
            }
        }

        // Populate output
        // Populate output
        let raw_out = out_buf.as_raw_mut();
        for out_sample in raw_out.iter_mut() {
            if let Some(popped) = self.buffer.pop_front() {
                *out_sample = popped;
            } else {
                *out_sample = 0.0;
            }
        }

        // out_buf is AudioBuffer
        outputs.push(DataValue::Audio(out_buf));
        DataBatch::new(outputs)
    }

    fn latency_samples(&self) -> u32 {
        self.latency
    }

    fn tail_samples(&self) -> u32 {
        self.latency
    }
}

// Mock Source Node (Single Impulse)
#[derive(Debug)]
struct PulseNode;
impl GraphNode for PulseNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "VerifyLatencyCompensation".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Output",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        drop(inputs.into_inner());
        let mut outputs: Vec<DataValue> = vec![];
        let mut buf = pool.get_audio_buffer(frames, 2);
        buf.fill(0.0);
        // Pulse at index 0 (Left channel) and 1 (Right channel)
        // buf is AudioBuffer. use iter or as_raw_mut
        let raw = buf.as_raw_mut();
        if !raw.is_empty() {
            raw[0] = 1.0;
            if raw.len() > 1 {
                raw[1] = 1.0;
            }
        }
        outputs.push(DataValue::Audio(buf));
        DataBatch::new(outputs)
    }
}

// Mock Summing Node
#[derive(Debug)]
struct SumNode;
impl GraphNode for SumNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "VerifyLatencyCompensation".into(),
            inputs: vec![
                PortDefinition::new(
                    "in1",
                    vec![tonarack::audio::graph::DataType::Audio],
                    false.into(),
                    "test input 1",
                ),
                PortDefinition::new(
                    "in2",
                    vec![tonarack::audio::graph::DataType::Audio],
                    false.into(),
                    "test input 2",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "test output",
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
        let mut outputs = vec![];
        let inputs = inputs.into_inner();
        let mut out = pool.get_audio_buffer(frames, 2);
        out.fill(0.0);

        for input in inputs {
            if let DataValue::Audio(buf) = input {
                for (i, &sample) in buf.as_raw().iter().enumerate() {
                    if i < out.as_raw().len() {
                        out.as_raw_mut()[i] += sample;
                    }
                }
            }
        }

        outputs.push(DataValue::Audio(out));
        DataBatch::new(outputs)
    }
}

// Mock Output Node to capture result
#[derive(Debug)]
struct CaptureNode {
    pub captured: std::sync::Arc<std::sync::Mutex<Vec<f32>>>,
}
impl GraphNode for CaptureNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "VerifyLatencyCompensation".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![tonarack::audio::graph::DataType::Audio],
                false.into(),
                "Input",
            )],
            outputs: vec![],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        if let Some(DataValue::Audio(buf)) = inputs.first()
            && let Ok(mut lock) = self.captured.lock()
        {
            lock.extend_from_slice(buf.as_raw());
        }
        DataBatch::new(vec![])
    }
}

#[test]
fn test_latency_compensation() {
    let (tx, rx) = unbounded::<AudioCommand>();

    // Setup Backend
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // 1. Create Nodes
    let id_source = NodeId::default();
    let id_delay = NodeId::default(); // Latency = 100 samples
    let id_sum = NodeId::default();
    let id_out = NodeId::default();

    let captured_data = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

    let node_pulse = PulseNode;
    let node_delay = LatencyNode::new(100);
    let node_sum = SumNode;
    let node_out = CaptureNode {
        captured: captured_data.clone(),
    };

    let mut definitions = audio_engine::hashbrown::HashMap::new();
    definitions.insert(id_source.into(), node_pulse.definition());
    definitions.insert(id_delay.into(), node_delay.definition());
    definitions.insert(id_sum.into(), node_sum.definition());
    definitions.insert(id_out.into(), node_out.definition());

    // 1. Spawn Nodes via Command
    tx.send(AudioCommand::SpawnNode(
        id_source.into(),
        Box::new(node_pulse),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(
        id_delay.into(),
        Box::new(node_delay),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(id_sum.into(), Box::new(node_sum)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_out.into(), Box::new(node_out)))
        .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(id_out.into())))
        .unwrap();

    // 2. Define Topology
    let wires = vec![
        RenderWire {
            source: id_source.into(),
            source_port: 0,
            target: id_sum.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_source.into(),
            source_port: 0,
            target: id_delay.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: id_delay.into(),
            source_port: 0,
            target: id_sum.into(),
            target_port: 1,
            feedback: false,
        },
        RenderWire {
            source: id_sum.into(),
            source_port: 0,
            target: id_out.into(),
            target_port: 0,
            feedback: false,
        },
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order: vec![
            vec![ExecutionUnit::Node(id_source.into())],
            vec![ExecutionUnit::Node(id_delay.into())],
            vec![ExecutionUnit::Node(id_sum.into())],
            vec![ExecutionUnit::Node(id_out.into())],
        ],
        definitions: definitions.into_iter().collect(),
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    let buffer_size = 512;
    tx.send(AudioCommand::ForceRebuild).unwrap();
    // We can just call process with empty buffer to trigger rebuild as buffers are empty

    let mut output_buffer = vec![0.0; buffer_size];

    state.process(&mut output_buffer, None, &rx); // Block 1 (0-256)

    let captured = captured_data.lock().unwrap();

    // Path A (Compensated): Delayed by 100 -> Pulse at 100.
    // Path B (LatencyNode): Should be delayed by 100 internally -> Pulse at 100.

    let cap = &*captured;

    // For debugging
    // println!("Captured: {:?}", &cap[0..200]);

    // Check silence before 100 (allow some small float error? No, exact 0 expected for digital silence)
    for i in 0..100 {
        assert_eq!(
            cap[i * 2],
            0.0,
            "Expected silence at sample {}, got {}",
            i,
            cap[i * 2]
        );
    }

    assert_eq!(
        cap[200], 2.0,
        "Expected aligned pulse (2.0) at sample 100, got {}",
        cap[200]
    );
    drop(captured);

    println!("PDC Verification Successful: Signals aligned at sample 100.");
}
