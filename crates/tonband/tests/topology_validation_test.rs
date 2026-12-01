#![cfg(feature = "all_modules")]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId},
    modules::{amplifier::AmplifierNode, noise::NoiseNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_invalid_wire_fails_validation() {
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let noise_id = NodeId::new();
    let amp_id = NodeId::new();

    let sender = context.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            noise_id,
            Box::new(NoiseNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            amp_id,
            Box::new(AmplifierNode::default()),
        ))
        .unwrap();

    let wires = vec![
        RenderWire {
            source: noise_id,
            source_port: 999, // INVALID index
            target: amp_id,
            target_port: 0, // VALID
            feedback: false,
        },
        RenderWire {
            source: noise_id,
            source_port: 0, // VALID
            target: amp_id,
            target_port: 999, // INVALID index
            feedback: false,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(noise_id)],
                vec![ExecutionUnit::Node(amp_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    context.render(0.01, |_| {});

    assert_eq!(
        context.state.last_validation_errors.len(),
        2,
        "Expected exactly 2 validation errors: {:?}",
        context.state.last_validation_errors
    );
    assert!(
        matches!(
            context.state.last_validation_errors[0],
            tonband::engine::ValidationError::MissingOutputPort { port: 999, .. }
        ),
        "Expected MissingOutputPort with port 999, got: {:?}",
        context.state.last_validation_errors[0]
    );
    assert!(
        matches!(
            context.state.last_validation_errors[1],
            tonband::engine::ValidationError::MissingInputPort { port: 999, .. }
        ),
        "Expected MissingInputPort with port 999, got: {:?}",
        context.state.last_validation_errors[1]
    );
}
