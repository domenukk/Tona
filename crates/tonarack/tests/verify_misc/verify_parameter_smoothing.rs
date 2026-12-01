use tonarack::audio::graph::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, NodeDefinition, ParameterSmoother,
    PortDefinition, ProcessContext,
};

#[derive(Debug)]
struct TestNode {
    smoother: ParameterSmoother,
    value: f32,
}

impl Default for TestNode {
    fn default() -> Self {
        Self {
            smoother: ParameterSmoother::new(0.0),
            value: 0.0,
        }
    }
}

impl GraphNode for TestNode {
    audio_engine::impl_graph_node_as_any!();
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "VerifyParameterSmoothing".into(),
            inputs: vec![],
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
        mut _inputs: tonarack::audio::graph::DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> tonarack::audio::graph::DataBatch {
        let mut out = pool.get_audio_buffer(frames, 1);

        self.smoother
            .get_smoothed_buffer(None, frames, out.as_raw_mut());

        tonarack::audio::graph::DataBatch::new(vec![DataValue::Audio(out)])
    }

    fn set_parameter(&mut self, _name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            self.value = v;
            self.smoother.set_target(v);
        }
    }
}

#[test]
fn test_parameter_smoothing() {
    let mut node = TestNode::default();
    let frames = 128;
    let mut pool = AudioBufferPool::default();
    let context = ProcessContext::default();

    // 1. Initial State (0.0)
    let inputs = DataBatch::new(vec![]);
    let out1_vec = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out1 = out1_vec;
    if let DataValue::Audio(buf) = &out1[0] {
        let raw = buf.as_raw();
        assert_eq!(raw[0], 0.0);
        assert_eq!(raw[frames - 1], 0.0);
    } else {
        panic!("Expected Audio output");
    }

    // 2. Change Target to 1.0 (Step Jump)
    node.set_parameter("param", DataValue::Control(1.0));

    // 3. Process Next Block (Should interpolate)
    let inputs = DataBatch::new(vec![]);
    let out2_vec = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out2 = out2_vec;
    if let DataValue::Audio(buf) = &out2[0] {
        let raw = buf.as_raw();
        // First sample should be close to 0 but moving up
        assert!(raw[0] > 0.0);
        assert!(raw[0] < 0.1);

        // Last sample should be higher
        assert!(raw[frames - 1] > raw[0]);

        println!("Smoothing start: {}, end: {}", raw[0], raw[frames - 1]);
    }

    // 4. Process Next Block (Should continue interpolating/reach end)
    let inputs = DataBatch::new(vec![]);
    let out3_vec = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    if let DataValue::Audio(buf) = &out3_vec[0] {
        let raw = buf.as_raw();
        // Third block should be closer to 1.0 than the second block was
        assert!(
            raw[frames - 1] > raw[0],
            "Smoothing should still be progressing"
        );
    }

    // 4. Process more blocks until settling (approx verify)
    for _ in 0..10 {
        let inputs = DataBatch::new(vec![]);
        let mut outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        outputs.clear(&mut pool);
    }

    let inputs = DataBatch::new(vec![]);
    let out_settled_vec = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();
    let out_settled = out_settled_vec;
    if let DataValue::Audio(buf) = &out_settled[0] {
        // Should be close to 1.0
        assert!((buf.as_raw()[0] - 1.0).abs() < 0.01);
    }
}
