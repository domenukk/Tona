use tonband::{
    commands::{AudioCommand, RenderWire, TrackRoutingData},
    engine::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
    track::SendRouting,
};

#[derive(Debug)]
pub struct LatencyNode {
    buffer: Vec<f32>,
}

impl Default for LatencyNode {
    fn default() -> Self {
        Self {
            buffer: vec![0.0; 512],
        }
    }
}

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
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, ctx.channels);
        out.as_raw_mut().fill(0.0);

        if let Some(DataValue::Audio(in_buf)) = inputs.0.as_vec().first() {
            let in_data = in_buf.as_raw();
            let out_data = out.as_raw_mut();

            for (i, &s) in in_data.iter().enumerate() {
                out_data[i] = self.buffer[0];
                self.buffer.remove(0);
                self.buffer.push(s);
            }
        } else {
            let out_data = out.as_raw_mut();
            for item in out_data.iter_mut().take(frames) {
                *item = self.buffer[0];
                self.buffer.remove(0);
                self.buffer.push(0.0);
            }
        }

        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        inputs.return_to_pool(pool);
        batch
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

struct DummyCmdReceiver;
impl tonband::engine::CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_send_pdc_alignment() {
    let mut state = AudioThreadState::new(1, 44_100.0);

    let impulse_id = NodeId::new();
    let latent_id = NodeId::new();
    let sum_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        impulse_id,
        Box::new(ImpulseNode::default()),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        latent_id,
        Box::new(LatencyNode::default()),
    ));
    state.handle_command(AudioCommand::SpawnNode(sum_id, Box::new(SumNode)));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(impulse_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                latent_id,
                "in".into(),
            )),
            first_fx_node: None,
            sends: Some(vec![SendRouting {
                target_node: sum_id,
                target_port: "in1".into(),
                amount: 1.0,
                post_fx: true,
                post_fader: false,
                gain_node_id: None,
            }]),
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: 2,
            input: None,
            output_node: Some(latent_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                sum_id,
                "in0".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: 3,
            input: None,
            output_node: Some(sum_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::SetMasterOutput(Some(sum_id)));

    let implicit_wires = state.get_implicit_wires();
    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![impulse_id, latent_id, sum_id];
    scheduler.analyze_graph(&nodes, &implicit_wires);

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: implicit_wires
            .iter()
            .map(|w| RenderWire {
                source: w.output_node,
                source_port: w.output_port,
                target: w.input_node,
                target_port: w.input_port,
                feedback: false,
            })
            .collect(),
        execution_order: scheduler.execution_order.clone(),
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 1024]; // 1024 frames mono

    // First block
    state.process(&mut out_buffer[0..512], None, &dummy_rx);
    // Second block
    state.process(&mut out_buffer[512..1024], None, &dummy_rx);

    println!("Non-zero samples:");
    for (i, v) in out_buffer.iter().enumerate() {
        if *v > 0.0 {
            println!("Frame {i}: {v}");
        }
    }

    assert!(
        (out_buffer[0] - 0.0).abs() < 0.001,
        "Expected delayed impulse to not appear at 0"
    );
    assert!(
        out_buffer[512] > 0.5,
        "Expected Both Branches to be aligned at frame 512, due to PDC!"
    );
}
