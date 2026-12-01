use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, PortDefinition, PortType, ProcessContext,
    },
    offline_renderer::OfflineRenderContext,
};

#[derive(Debug, Default)]
pub struct LatencyNode;

impl GraphNode for LatencyNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "Latency".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
            outputs: vec![PortDefinition::new(
                "Out",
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
        _frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let ret = inputs.clone_with_pool(pool);
        inputs.return_to_pool(pool);
        ret
    }
}

#[derive(Debug, Default)]
pub struct ImpulseNode {
    fired: bool,
}

impl GraphNode for ImpulseNode {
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
            name: "Impulse".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "Out",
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
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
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
pub struct SumNode;
impl GraphNode for SumNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "Sum".into(),
            inputs: vec![
                PortDefinition::new("in0", vec![DataType::Audio], PortType::Mandatory, ""),
                PortDefinition::new("in1", vec![DataType::Audio], PortType::Mandatory, ""),
            ],
            outputs: vec![PortDefinition::new(
                "Out",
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
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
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

#[test]
fn test_pdc_alignment() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 1);
    let sender = ctx.command_sender();

    let impulse_id = NodeId::new();
    let latent_id = NodeId::new();
    let sum_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            impulse_id,
            Box::new(ImpulseNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(latent_id, Box::new(LatencyNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(sum_id, Box::new(SumNode)))
        .unwrap();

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

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(impulse_id)],
                vec![ExecutionUnit::Node(latent_id)],
                vec![ExecutionUnit::Node(sum_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(sum_id)))
        .unwrap();

    let buf = ctx.render(1024.0 / 44_100.0, |_| {});

    // Debug print
    println!("Non-zero samples:");
    for (i, v) in buf.iter().enumerate() {
        if *v > 0.0 {
            println!("Frame {i}: {v}");
        }
    }

    assert!(
        (buf[0] - 0.995).abs() < 0.05,
        "Expected Branch A impulse at frame 0, got {}",
        buf[0]
    );
    assert!(
        (buf[512] - 0.995).abs() < 0.05,
        "Expected Branch B impulse delayed by PDC at frame 512, got {}",
        buf[512]
    );
}
