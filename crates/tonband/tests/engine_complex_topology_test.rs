use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, ExecutionUnit, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
    offline_renderer::OfflineRenderContext,
};

#[derive(Debug, Default)]
pub struct IdentityNode;
impl GraphNode for IdentityNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "Identity".into(),
            inputs: vec![
                PortDefinition::new("in", vec![DataType::Audio], PortType::Optional, ""),
                PortDefinition::new("in1", vec![DataType::Audio], PortType::Optional, ""),
                PortDefinition::new("in2", vec![DataType::Audio], PortType::Optional, ""),
            ],
            outputs: vec![
                PortDefinition::new("Out", vec![DataType::Audio], PortType::Optional, ""),
                PortDefinition::new("Out2", vec![DataType::Audio], PortType::Optional, ""),
            ],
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
fn test_complex_figure8_topology() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    let node_a = NodeId::new();
    let node_b = NodeId::new();
    let node_c = NodeId::new();
    let node_d = NodeId::new();
    let node_e = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(node_a, Box::new(IdentityNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(node_b, Box::new(IdentityNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(node_c, Box::new(IdentityNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(node_d, Box::new(IdentityNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(node_e, Box::new(IdentityNode)))
        .unwrap();

    let wires = vec![
        RenderWire {
            source: node_a,
            source_port: 0,
            target: node_b,
            target_port: 1,
            feedback: false,
        },
        RenderWire {
            source: node_b,
            source_port: 0,
            target: node_c,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: node_c,
            source_port: 0,
            target: node_a,
            target_port: 0,
            feedback: true,
        },
        RenderWire {
            source: node_b,
            source_port: 1,
            target: node_d,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: node_d,
            source_port: 0,
            target: node_e,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: node_e,
            source_port: 0,
            target: node_b,
            target_port: 2,
            feedback: true,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(node_a), ExecutionUnit::Node(node_d)],
                vec![ExecutionUnit::Node(node_b), ExecutionUnit::Node(node_e)],
                vec![ExecutionUnit::Node(node_c)],
            ],
            definitions: vec![],
        })
        .unwrap();

    let render_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let called = render_called.clone();
    ctx.render(0.1, move |_| {
        called.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    assert!(
        render_called.load(std::sync::atomic::Ordering::Relaxed),
        "Render callback was never executed"
    );
}
