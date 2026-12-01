use tonband::{
    buffer_pool::AudioBufferPool,
    commands::AudioCommand,
    graph::{
        DataBatch, DataValue, GraphNode, NodeDefinition, PortDefinition, PortType, ProcessContext,
    },
};

#[derive(Debug)]
pub struct ConstantDcNode {
    pub value: f32,
    pub is_source: bool,
}

impl GraphNode for ConstantDcNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        self.is_source
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ConstantDcNode".into(),
            inputs: vec![PortDefinition::new(
                "input",
                vec![tonband::graph::DataType::Audio],
                PortType::Optional,
                "",
            )],
            outputs: vec![PortDefinition::new(
                "output",
                vec![tonband::graph::DataType::Audio],
                PortType::Optional,
                "",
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
        let mut out = pool.get_audio_buffer(frames, 2);
        out.as_raw_mut().fill(self.value);

        if !self.is_source {
            if let Some(DataValue::Audio(in_buf)) = inputs.get(0) {
                let in_val = in_buf.as_raw()[0];
                println!("DEBUG DC: in_val={in_val}");
                out.mix_from(in_buf, 1.0).unwrap();
            } else {
                println!("DEBUG DC: in_buf is None!");
            }
        }

        let mut batch = pool.get_data_batch(1);
        batch.push_with_pool(DataValue::Audio(out), pool);
        batch
    }
}

pub struct DummyCmdReceiver;

impl tonband::engine::CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}
