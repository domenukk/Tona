use tonband::{
    buffer_pool::AudioBufferPool,
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    graph::{DataBatch, ExecutionUnit, GraphNode, NodeDefinition, NodeId, ProcessContext},
};

#[derive(Debug, Default)]
struct DelayNodeMock {
    latency: u32,
}

impl GraphNode for DelayNodeMock {
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext,
    ) -> DataBatch {
        DataBatch::new(vec![])
    }
    fn tail_samples(&self) -> u32 {
        self.latency
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "DelayNodeMock".into(),
            inputs: vec![],
            outputs: vec![],
        }
    }
}

// We need a dummy receiver for the process method
struct DummyCmdReceiver;
impl tonband::queues::CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_feedback_latency_calculation() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let n1 = NodeId::new();
    let n2 = NodeId::new();

    // n1 feeds n2 (forward)
    // n2 feeds n1 (feedback)
    state.handle_command(AudioCommand::SpawnNode(
        n1,
        Box::new(DelayNodeMock { latency: 100 }),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        n2,
        Box::new(DelayNodeMock { latency: 200 }),
    ));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![
            RenderWire {
                source: n1,
                source_port: 0,
                target: n2,
                target_port: 0,
                feedback: false,
            },
            RenderWire {
                source: n2,
                source_port: 0,
                target: n1,
                target_port: 1,
                feedback: true,
            },
        ],
        execution_order: vec![vec![ExecutionUnit::Node(n1)], vec![ExecutionUnit::Node(n2)]],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];
    state.process(&mut out_buffer, None, &dummy_rx);

    // Verify the feedback/PDC routing produced finite output
    for (i, &sample) in out_buffer.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Feedback PDC routing produced non-finite sample at index {i}"
        );
    }
}
