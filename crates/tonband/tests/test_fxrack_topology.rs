use tonband::{
    buffer_pool::AudioBufferPool,
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    graph::{
        DataBatch, DataValue, ExecutionUnit, GraphNode, NodeDefinition, NodeId, PortDefinition,
        ProcessContext,
    },
};

#[derive(Debug)]
struct ConstantDcNode {
    value: f32,
}

impl GraphNode for ConstantDcNode {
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
            name: "TestVinerackTopology".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "output",
                vec![tonband::graph::DataType::Audio],
                false.into(),
                "",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        mut _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext,
    ) -> DataBatch {
        let mut out = pool.get_audio_buffer(frames, 2);
        out.as_raw_mut().fill(self.value);
        let mut batch = DataBatch::new(Vec::new());
        batch.push_with_pool(DataValue::Audio(out), pool);
        batch
    }
}

struct DummyCmdReceiver;

impl CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        // Pop does from end, reverse for queue behavior but for this test we'll handle manually
        None // We'll just pump directly
    }
}

#[test]
fn test_topology_swap_no_clicks() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    // Create a node that outputs +1.0
    let dc1_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        dc1_id,
        Box::new(ConstantDcNode { value: 1.0 }),
    ));

    // Create a node that outputs -1.0
    let dc2_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        dc2_id,
        Box::new(ConstantDcNode { value: -1.0 }),
    ));

    state.handle_command(AudioCommand::SetMasterOutput(Some(dc1_id)));

    // Topology 1: Output = DC1 (+1.0)
    let topo1_wires = vec![];
    let topo1_exec = vec![vec![ExecutionUnit::Node(dc1_id)]];

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: topo1_wires,
        execution_order: topo1_exec,
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    // Process a block (this will be a fade-in from 0.0 because of initial state)
    state.process(&mut out_buffer, None, &dummy_rx);

    // Process a few more blocks to ensure it's stable at +1.0
    for _ in 0..10 {
        state.process(&mut out_buffer, None, &dummy_rx);
    }

    // Ensure it's outputting DC near +1.0
    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.05,
            "Expected DC value near 1.0, got {sample}"
        );
    }

    // Now hot swap topology to DC2
    let topo2_wires = vec![];
    let topo2_exec = vec![vec![ExecutionUnit::Node(dc2_id)]];

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: topo2_wires,
        execution_order: topo2_exec,
        definitions: vec![],
    });
    // We must also tell the engine to pull from the new master node!
    state.handle_command(AudioCommand::SetMasterOutput(Some(dc2_id)));

    // Make sure we output the other topology (-1.0) smoothly?
    state.process(&mut out_buffer, None, &dummy_rx);

    let mut has_nan = false;
    let mut click_detected = false;
    let mut prev_sample = out_buffer[0];

    for sample in &out_buffer {
        if sample.is_nan() {
            has_nan = true;
        }

        let delta = (*sample - prev_sample).abs();
        if delta > 0.5 {
            // A massive sudden jump in a single sample
            click_detected = true;
            println!("Click detected: prev={prev_sample}, curr={sample}, delta={delta}");
        }
        prev_sample = *sample;
    }

    assert!(!has_nan, "Found NaN in output after topology swap!");
    assert!(
        !click_detected,
        "Found a click (large delta) in output after topology swap!"
    );
}
