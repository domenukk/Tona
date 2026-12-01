use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PortDefinition, ProcessContext, patch::ModulationBinding,
    },
};

const PORT_OUT: &str = "out";
const PARAM_TEST: &str = "test_param";
const PARAM_TEST_LABEL: &str = "Test Param";
const CONTROL_VALUE: f32 = 0.75;
const MOD_AMOUNT: f32 = 1.0;
const SOURCE_NODE_NAME: &str = "DummySource";
const TARGET_NODE_NAME: &str = "DummyTarget";

#[derive(Debug)]
pub struct DummySourceNode;

impl GraphNode for DummySourceNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: SOURCE_NODE_NAME.into(),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                PORT_OUT,
                vec![DataType::Control],
                false.into(),
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut out = DataBatch::new(Vec::new());
        out.push(DataValue::Control(CONTROL_VALUE));
        out
    }
}

#[derive(Debug)]
pub struct DummyTargetNode {
    pub last_param_value: f32,
}

impl GraphNode for DummyTargetNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: TARGET_NODE_NAME.into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }
    fn parameters(&self) -> Vec<tonband::graph::ParameterDefinition> {
        vec![tonband::graph::ParameterDefinition::new(
            PARAM_TEST,
            PARAM_TEST_LABEL,
            0.0,
            1.0,
            0.0,
        )]
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if name == PARAM_TEST
            && let Some(v) = value.as_control()
        {
            self.last_param_value = v;
        }
    }
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        DataBatch::new(Vec::new())
    }
}

#[test]
fn test_dynamic_routing_resolution() {
    struct EmptyCommandReceiver;
    impl tonband::engine::CommandReceiver for EmptyCommandReceiver {
        fn try_receive(&self) -> Option<AudioCommand> {
            None
        }
    }

    let mut state = AudioThreadState::new(2, 44_100.0);

    let source_id = NodeId::new();
    let target_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        source_id,
        Box::new(DummySourceNode),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        target_id,
        Box::new(DummyTargetNode {
            last_param_value: 0.0,
        }),
    ));

    let modulations = vec![ModulationBinding {
        source_node: source_id,
        source_port: 0,
        target_node: target_id,
        target_port: 0,
        target_parameter: PARAM_TEST.into(),
        amount: MOD_AMOUNT,
        curve: tonband::graph::ScalingCurve::Linear,
        polarity: tonband::graph::PolarityMode::Bipolar,
    }];

    state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order: Vec::new(),
        definitions: Vec::new(),
        modulations,
    });

    let mut out_buffer = vec![0.0; 256];
    state.process(&mut out_buffer, None, &EmptyCommandReceiver);

    // Check that the engine correctly resolved the routing into `node_modulations` array
    let dense_id = state.node_id_to_dense.get(&target_id).unwrap();
    let mods = state.node_modulations[*dense_id].as_ref().unwrap();

    assert_eq!(mods.len(), 1);

    // `0` is correct here because `PARAM_TEST` ("test_param") is the first (and only)
    // parameter defined in `DummyTargetNode::parameters()`, so its index (`local_idx`) is 0.
    assert_eq!(mods[0].target_param_idx, 0);
    if let tonband::graph::ModulationSource::Port(src, port) = mods[0].source {
        // `src` is 0 because `source_id` is the first node to be resolved/processed
        assert_eq!(src, 0);
        // `port` is 0 because `source_port` in `ModulationBinding` was 0
        assert_eq!(port, 0);
    } else {
        panic!("Expected Port modulation source");
    }
}
