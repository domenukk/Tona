use tonband::{
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PolarityMode, PortDefinition, ProcessContext, ScalingCurve, patch::ModulationBinding,
    },
};

struct EmptyCommandReceiver;
impl CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

const CONTROL_VAL_1: f32 = 0.5;
const CONTROL_VAL_2: f32 = -0.8;

#[derive(Debug)]
pub struct ConstantModSourceNode {
    val: f32,
}

impl GraphNode for ConstantModSourceNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ModSource".into(),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
        }
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut buf = pool.get_audio_buffer(frames, 1);
        buf.as_raw_mut().fill(self.val);
        let mut out = DataBatch::new(Vec::new());
        out.push(DataValue::Audio(buf));
        out
    }
}

#[derive(Debug)]
pub struct ModulationTargetNode {
    pub received_param_slice: Vec<f32>,
}

impl GraphNode for ModulationTargetNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ModTarget".into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        }
    }
    fn parameters(&self) -> Vec<tonband::graph::ParameterDefinition> {
        vec![tonband::graph::ParameterDefinition::new(
            "target_param",
            "Target Param",
            0.0,
            1.0,
            0.0,
        )]
    }
    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        if let Some(param_slice) = ctx.param_slice(0) {
            self.received_param_slice = param_slice.to_vec();
        }
        DataBatch::new(Vec::new())
    }
}

#[test]
fn test_multi_source_modulation_summation_and_metadata() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    let mut state = AudioThreadState::new(1, 44_100.0);

    let src1_id = NodeId::new();
    let src2_id = NodeId::new();
    let target_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        src1_id,
        Box::new(ConstantModSourceNode { val: CONTROL_VAL_1 }),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        src2_id,
        Box::new(ConstantModSourceNode { val: CONTROL_VAL_2 }),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        target_id,
        Box::new(ModulationTargetNode {
            received_param_slice: Vec::new(),
        }),
    ));

    // Source 1: val = 0.5, amount = 0.5, linear, bipolar -> 0.25
    // Source 2: val = -0.8, amount = 1.0, linear, unipolar -> clipped to 0.0
    // Sum = 0.25 + 0.0 = 0.25
    let modulations = vec![
        ModulationBinding {
            source_node: src1_id,
            source_port: 0,
            target_node: target_id,
            target_port: 0,
            target_parameter: "target_param".into(),
            amount: 0.5,
            curve: ScalingCurve::Linear,
            polarity: PolarityMode::Bipolar,
        },
        ModulationBinding {
            source_node: src2_id,
            source_port: 0,
            target_node: target_id,
            target_port: 0,
            target_parameter: "target_param".into(),
            amount: 1.0,
            curve: ScalingCurve::Linear,
            polarity: PolarityMode::Unipolar,
        },
    ];

    let execution_order = vec![vec![
        tonband::graph::ExecutionUnit::Node(src1_id),
        tonband::graph::ExecutionUnit::Node(src2_id),
        tonband::graph::ExecutionUnit::Node(target_id),
    ]];

    let src1_def = ConstantModSourceNode { val: CONTROL_VAL_1 }.definition();
    let src2_def = ConstantModSourceNode { val: CONTROL_VAL_2 }.definition();
    let target_def = ModulationTargetNode {
        received_param_slice: Vec::new(),
    }
    .definition();

    let definitions = vec![
        (src1_id, src1_def),
        (src2_id, src2_def),
        (target_id, target_def),
    ];

    state.handle_command(AudioCommand::UpdateTopology {
        wires: Vec::new(),
        execution_order,
        definitions,
        modulations,
    });

    let mut out_buffer = vec![0.0; 256];
    state.process(&mut out_buffer, None, &EmptyCommandReceiver);

    let target_dense = state.node_id_to_dense[&target_id];
    let target_node_dyn = state.nodes[target_dense].as_ref().unwrap();
    let target_node = target_node_dyn
        .as_any()
        .downcast_ref::<ModulationTargetNode>()
        .unwrap();

    assert_eq!(target_node.received_param_slice.len(), 256);
    for &sample in &target_node.received_param_slice {
        assert!(
            (sample - 0.25).abs() < 1e-5,
            "Expected summed modulation value 0.25, got {sample}"
        );
    }
}
