use audio_engine::graph::ExecutionUnit;
use tonarack::{
    audio::{
        backend::{AudioCommand, AudioThreadState, RenderWire},
        graph::{GraphNode, NodeId},
    },
    modules::{oscillator::OscillatorNode, output::OutputNode},
};

#[test]
fn verify_output_node_strict_routing() {
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);
    let (tx, rx) = crossbeam_channel::unbounded();

    let id_osc = NodeId(uuid::Uuid::new_v4());
    let id_out = NodeId(uuid::Uuid::new_v4());

    // 1. Setup Nodes and Definitions
    let node_osc = OscillatorNode::default();
    let node_out = OutputNode::default();

    let definitions = vec![
        (id_osc.into(), node_osc.definition()),
        (id_out.into(), node_out.definition()),
    ];

    // 1b. Spawn Nodes
    tx.send(AudioCommand::SpawnNode(id_osc.into(), Box::new(node_osc)))
        .unwrap();
    tx.send(AudioCommand::SpawnNode(id_out.into(), Box::new(node_out)))
        .unwrap();

    // 2. Connect Osc -> Out
    let wires = vec![RenderWire {
        source: id_osc.into(),
        source_port: 0,
        target: id_out.into(),
        target_port: 0,
        feedback: false,
    }];
    let execution_order = vec![
        vec![ExecutionUnit::Node(id_osc.into())],
        vec![ExecutionUnit::Node(id_out.into())],
    ];

    tx.send(AudioCommand::UpdateTopology {
        wires,
        execution_order,
        definitions,
        modulations: std::vec::Vec::new(),
    })
    .unwrap();

    // 3. Verify Silence (No Master Set)
    let mut output_buf = vec![0.0; 128];
    state.process(&mut output_buf, None, &rx);

    let max_amp_silence = output_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert_eq!(
        max_amp_silence, 0.0,
        "Should be silent when no master output is set"
    );

    // 4. Set Master Output
    tx.send(AudioCommand::SetMasterOutput(Some(id_out.into())))
        .unwrap();

    // 5. Verify Sound
    state.process(&mut output_buf, None, &rx);
    let max_amp_sound = output_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_amp_sound > 0.0,
        "Should produce sound when master output is set"
    );

    // 6. Unset Master Output (arms the ~2 ms raised-cosine declick fadeout: 88 frames at 44.1 kHz).
    tx.send(AudioCommand::SetMasterOutput(None)).unwrap();

    // 7. First 64-frame stereo block sits inside the 88-frame declick fadeout and must decay.
    state.process(&mut output_buf, None, &rx);
    let fade_start_amp = output_buf[0].abs().max(output_buf[1].abs());
    let fade_end_amp = output_buf[output_buf.len() - 2]
        .abs()
        .max(output_buf[output_buf.len() - 1].abs());
    assert!(
        fade_start_amp > 0.0 && fade_end_amp < fade_start_amp,
        "Expected master disconnect declick fadeout to decay smoothly (start={fade_start_amp}, end={fade_end_amp})"
    );

    // 8. Drain the remaining 24 frames of the ~2 ms declick fadeout, then verify strict silence.
    state.process(&mut output_buf, None, &rx);
    state.process(&mut output_buf, None, &rx);
    let max_amp_silence_2 = output_buf.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert_eq!(
        max_amp_silence_2, 0.0,
        "Should be silent once master disconnect declick fadeout finishes"
    );
}
