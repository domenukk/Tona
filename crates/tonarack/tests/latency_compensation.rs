use audio_engine::{graph::ExecutionUnit, queues::CommandQueue};
use tonarack::audio::{
    backend::{AudioCommand, AudioThreadState, RenderWire},
    dsp::DelayLine,
    graph::{
        AudioBufferPool, DataBatch, DataType, GraphNode, NodeDefinition, NodeId, PortDefinition,
        ProcessContext,
    },
};

#[derive(Debug)]
struct ImpulseNode {
    fired: bool,
}
impl GraphNode for ImpulseNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "LatencyCompensation".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "Out",
            )],
        }
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        inputs.clear(pool);
        let mut buf = pool.get_audio_buffer(frames, context.channels);

        if !self.fired {
            let raw = buf.as_raw_mut();
            if !raw.is_empty() {
                raw[0] = 0.4; // Impulse at sample 0
                // Also duplicate to channel 1 if stereo
                if context.channels > 1 && raw.len() > 1 {
                    raw[1] = 0.4;
                }
            }
            self.fired = true;
        }

        inputs.push(tonarack::audio::graph::DataValue::Audio(buf));
        inputs
    }
}

#[derive(Debug)]
struct LatencyNode {
    latency: usize,
    delay: DelayLine,
}
impl LatencyNode {
    fn new(latency: usize) -> Self {
        // Test uses Stereo (2 channels)
        // Latency in frames. DelayLine in floats.
        let mut delay = DelayLine::new(44100 * 2);
        delay.set_delay((latency * 2) as f32);
        Self { latency, delay }
    }
}
impl GraphNode for LatencyNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "LatencyCompensation".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                false.into(),
                "In",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "Out",
            )],
        }
    }
    fn latency_samples(&self) -> u32 {
        self.latency as u32
    }
    fn tail_samples(&self) -> u32 {
        self.latency as u32
    }
    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        let mut val = inputs.pop_audio_or_zeroed(pool, frames, context.channels);
        if let tonarack::audio::graph::DataValue::Audio(ref mut buf) = val {
            self.delay.process_block_inplace(buf.as_raw_mut());
        }
        inputs.clear(pool);
        inputs.push(val);
        inputs
    }
}

#[derive(Debug, Default)]
struct SumNode;
impl GraphNode for SumNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "LatencyCompensation".into(),
            inputs: vec![
                PortDefinition::new("in1", vec![DataType::Audio], false.into(), "In1"),
                PortDefinition::new("in2", vec![DataType::Audio], false.into(), "In2"),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "Out",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext,
    ) -> DataBatch {
        // Sum all audio inputs
        let mut acc = pool.get_audio_buffer(frames, context.channels);

        for val in inputs.iter() {
            if let tonarack::audio::graph::DataValue::Audio(buf) = val {
                let r = acc.mix_from(buf, 1.0);
                if let Err(e) = r {
                    panic!("mix_from failed: {e}");
                }
            }
        }

        inputs.clear(pool);
        inputs.push(tonarack::audio::graph::DataValue::Audio(acc));
        inputs
    }
}

#[test]
fn test_latency_compensation_alignment() {
    let tx = CommandQueue::new();
    let rx = tx.clone();
    let mut state = AudioThreadState::new(2, 44100.0);

    let source_id = NodeId::new();
    let latency_id = NodeId::new();
    let sum_id = NodeId::new();

    let node_source = ImpulseNode { fired: false };
    let node_latency = LatencyNode::new(100);
    let node_sum = SumNode;

    let definitions = vec![
        (source_id.into(), node_source.definition()),
        (latency_id.into(), node_latency.definition()),
        (sum_id.into(), node_sum.definition()),
    ];

    tx.send(AudioCommand::SpawnNode(
        source_id.into(),
        Box::new(node_source),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(
        latency_id.into(),
        Box::new(node_latency),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(sum_id.into(), Box::new(node_sum)))
        .unwrap();

    let execution_order = vec![
        vec![ExecutionUnit::Node(source_id.into())],
        vec![ExecutionUnit::Node(latency_id.into())], // Latency depends on Source
        vec![ExecutionUnit::Node(sum_id.into())],     // Sum depends on Latency AND Source
    ];

    let wires = vec![
        RenderWire {
            source: source_id.into(),
            source_port: 0,
            target: latency_id.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: latency_id.into(),
            source_port: 0,
            target: sum_id.into(),
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: source_id.into(),
            source_port: 0,
            target: sum_id.into(),
            target_port: 1,
            feedback: false,
        },
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order,
        definitions,
        modulations: std::vec::Vec::new(),
    })
    .unwrap();
    tx.send(AudioCommand::SetMasterOutput(Some(sum_id.into())))
        .unwrap();

    // PROCESS
    let frames = 256;
    let mut output = vec![0.0; frames * 2];

    // Run process
    state.process(&mut output, None, &rx);

    // Note: Stereo interleaved.
    // Sample 100 is at index 100*2 = 200 (Left), 201 (Right).

    let left_channel: Vec<f32> = output.chunks(2).map(|c| c[0]).collect();

    // Check specific indices
    // Master soft-clipping only activates above 0.98; at 0.8 the sum of the aligned impulses (0.4 + 0.4) is linear at 0.8.
    let expected = 0.8;
    assert!(
        (left_channel[100] - expected).abs() < 1e-5,
        "Sample 100 should be {} (aligned impulses). Found {}.",
        expected,
        left_channel[100]
    );

    // Check silence before
    for (i, val) in left_channel.iter().enumerate().take(100) {
        assert_eq!(*val, 0.0, "Sample {i} should be silent. Found {}.", *val);
    }
}
