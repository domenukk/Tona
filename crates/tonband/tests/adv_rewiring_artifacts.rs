use tonband::{
    commands::AudioCommand,
    graph::{ExecutionUnit, NodeId},
    modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_live_rewiring_zero_artifacts() {
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let osc_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn an oscillator playing a sine wave (smooth)
    let osc = OscillatorNode {
        waveform: 0.0,
        ..OscillatorNode::default()
    };
    sender
        .send(AudioCommand::SpawnNode(osc_id, Box::new(osc)))
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(osc_id)))
        .unwrap();
    sender
        .send(AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(osc_id)]],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    let out_before = context.render(0.1, |_| {});

    sender
        .send(AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(osc_id)]],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    let out_after = context.render(0.1, |_| {});

    let mut max_delta = 0.0_f32;
    if !out_after.is_empty() {
        let mut prev = out_before.last().copied().unwrap_or(0.0);
        for &s in &out_after {
            let d = (s - prev).abs();
            if d > max_delta {
                max_delta = d;
            }
            prev = s;
        }
    }
    assert!(
        max_delta < 0.1,
        "Got massive artifact! Clicks and pops! max_delta= {max_delta}"
    );
}
