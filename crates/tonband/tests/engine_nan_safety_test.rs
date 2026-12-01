#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, NodeDefinition, NodeId, ProcessContext,
    },
    modules::amplifier::AmplifierNode,
    offline_renderer::OfflineRenderContext,
};

#[derive(Debug, Default)]
pub struct MaliciousNode;

impl GraphNode for MaliciousNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "Malicious".into(),
            inputs: vec![],
            outputs: vec![], // Not strict about ports for this test if we bypass validations
        }
    }

    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);

        // Fill half with NaN, half with Infinity
        let data = out.as_raw_mut();
        for i in 0..data.len() / 2 {
            data[i] = f32::NAN;
        }
        for i in (data.len() / 2)..data.len() {
            data[i] = f32::INFINITY;
        }

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[test]
fn test_engine_hot_path_nan_barrier() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);

    let bad_node = NodeId::new();
    let amp_node = NodeId::new();

    let sender = ctx.command_sender();
    sender
        .send(AudioCommand::SpawnNode(bad_node, Box::new(MaliciousNode)))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            amp_node,
            Box::new(AmplifierNode::default()),
        ))
        .unwrap();

    let wires = vec![RenderWire {
        source: bad_node,
        source_port: 0,
        target: amp_node,
        target_port: 0,
        feedback: false,
    }];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order: vec![
                vec![tonband::graph::ExecutionUnit::Node(bad_node)],
                vec![tonband::graph::ExecutionUnit::Node(amp_node)],
            ],
            definitions: vec![],
        })
        .unwrap();

    // Render should pull through the bad node, then amp node, and the engine's
    // hot-path safety guard should squash all NaNs/Infs to zeros before outputting or crashing.
    let buf = ctx.render(0.1, |_| {});

    for sample in buf {
        assert!(sample.is_finite(), "Output sample was not finite: {sample}");
        assert!(
            (sample - 0.0).abs() < f32::EPSILON,
            "Output sample was not clamped to 0.0"
        );
    }
}
