#![cfg(test)]
#![cfg(any(feature = "all_modules", feature = "aot-exports"))]
use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::{AudioThreadState, CommandReceiver},
    graph::{NodeId, Wire},
    modules::{
        delay::DelayNode, ladder_filter::LadderFilterNode, mixer::MixerNode,
        oscillator::OscillatorNode, reverb::ReverbNode,
    },
    scheduler::GraphScheduler,
};

struct DummyCmdReceiver;

impl CommandReceiver for DummyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_complex_modular_routing() {
    let mut state = AudioThreadState::new(128, 48_000.0);

    let osc_id = NodeId::new();
    let filter_id = NodeId::new();
    let delay_id = NodeId::new();
    let reverb_id = NodeId::new();
    let mixer_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(
        osc_id,
        Box::new(OscillatorNode::new(None)),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        filter_id,
        Box::<LadderFilterNode>::default(),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        delay_id,
        Box::new(DelayNode::new()),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        reverb_id,
        Box::<ReverbNode>::default(),
    ));
    state.handle_command(AudioCommand::SpawnNode(
        mixer_id,
        Box::<MixerNode>::default(),
    ));

    let wires = vec![
        Wire {
            output_node: osc_id,
            output_port: 0,
            input_node: filter_id,
            input_port: 0,
        },
        Wire {
            output_node: filter_id,
            output_port: 0,
            input_node: delay_id,
            input_port: 0,
        },
        Wire {
            output_node: filter_id,
            output_port: 0,
            input_node: reverb_id,
            input_port: 0,
        },
        Wire {
            output_node: delay_id,
            output_port: 0,
            input_node: mixer_id,
            input_port: 0,
        },
        Wire {
            output_node: reverb_id,
            output_port: 0,
            input_node: mixer_id,
            input_port: 1,
        },
    ];

    let mut scheduler = GraphScheduler::new();
    let nodes = vec![osc_id, filter_id, delay_id, reverb_id, mixer_id];
    scheduler.analyze_graph(&nodes, &wires);

    let render_wires: Vec<RenderWire> = wires
        .into_iter()
        .map(|w| RenderWire {
            source: w.output_node,
            source_port: w.output_port,
            target: w.input_node,
            target_port: w.input_port,
            feedback: false,
        })
        .collect();

    let mixer_dense_id = *state.node_id_to_dense.get(&mixer_id).unwrap();
    let mixer_def = state.nodes[mixer_dense_id].as_ref().unwrap().definition();

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: vec![(mixer_id, mixer_def)],
    });

    state.handle_command(AudioCommand::SetMasterOutput(Some(mixer_id)));

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];

    for _ in 0..10 {
        state.process(&mut out_buffer, None, &dummy_rx);
    }

    // Verify the complex routing graph produced finite output
    for (i, &sample) in out_buffer.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Complex routing produced non-finite sample at index {i}"
        );
    }
}
