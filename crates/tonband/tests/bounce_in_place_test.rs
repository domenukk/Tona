#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId},
    modules::oscillator::OscillatorNode,
    offline_renderer::{OfflineRenderContext, OfflineRenderMode},
};

#[test]
fn test_bounce_in_place_isolation() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let osc1 = NodeId::new();
    let osc2 = NodeId::new();

    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            osc1,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc2,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: osc1,
                source_port: 0,
                target: osc2,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(osc1)],
                vec![ExecutionUnit::Node(osc2)],
            ],
            definitions: vec![],
        })
        .unwrap();

    context.render(0.01, |_| {});

    let mut ctx_bounce = context.with_bounce_mode(osc1);

    assert_eq!(
        ctx_bounce.render_mode,
        OfflineRenderMode::BounceInPlace(osc1)
    );

    ctx_bounce.render(0.01, |_| {});

    assert!(
        !ctx_bounce.state.topology_execution_order.is_empty(),
        "Execution order should be restored to full mix after render step"
    );
}
