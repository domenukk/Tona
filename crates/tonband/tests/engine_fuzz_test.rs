#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use proptest::prelude::*;
use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId,
        ProcessContext,
    },
    modules::amplifier::AmplifierNode,
    offline_renderer::OfflineRenderContext,
};

// A node that outputs fuzz data
#[derive(Debug, Clone)]
pub struct FuzzNode {
    pub fuzz_data: Vec<f32>,
    pub position: usize,
}

impl GraphNode for FuzzNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "FuzzNode".into(),
            inputs: vec![],
            outputs: vec![],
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
        let data = out.as_raw_mut();
        for item in data.iter_mut() {
            if self.position < self.fuzz_data.len() {
                *item = self.fuzz_data[self.position];
                self.position += 1;
            } else {
                *item = 0.0;
            }
        }

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

proptest! {
    #[test]
    fn test_engine_graceful_fuzz_recovery(
        fuzz_input in prop::collection::vec(
            // We want a mix of valid, NaNs, Infs, and Subnormals
            prop_oneof![
                prop::num::f32::ANY,
                Just(f32::NAN),
                Just(f32::INFINITY),
                Just(f32::NEG_INFINITY),
                Just(1e-45_f32), // subnormal
            ],
            100..1000
        ),
        param_fuzz_value in prop::num::f32::ANY,
    ) {
        let mut ctx = OfflineRenderContext::new(44_100.0, 2);

        let bad_node = NodeId::new();
        let amp_node = NodeId::new();

        let sender = ctx.command_sender();

        // Spawn the malicious fuzz node
        sender
            .send(AudioCommand::SpawnNode(bad_node, Box::new(FuzzNode { fuzz_data: fuzz_input, position: 0 })))
            .unwrap();

        sender
            .send(AudioCommand::SpawnNode(
                amp_node,
                Box::new(AmplifierNode::default()),
            ))
            .unwrap();

        let wires = vec![
            RenderWire {
                source: bad_node,
                source_port: 0,
                target: amp_node,
                target_port: 0,
                feedback: false,
            }
        ];

        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires,
                execution_order: vec![
                    vec![ExecutionUnit::Node(bad_node)],
                    vec![ExecutionUnit::Node(amp_node)],
                ],
                definitions: vec![],
            })
            .unwrap();

        // Enqueue a parameter change that might be a NaN
        sender.send(AudioCommand::UpdateParam(amp_node, "gain".into(), param_fuzz_value)).unwrap();

        // Process a few chunks
        for _ in 0..5 {
            let buf = ctx.render(0.01, |_| {});
            for sample in buf {
                // Ensure the engine outputs finite audio and caught the NaNs/Infs
                prop_assert!(sample.is_finite(), "Output sample was not finite: {}", sample);
            }
        }
    }
}
