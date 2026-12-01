#![cfg(feature = "std")]
#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use std::time::Instant;

use tonband::{
    commands::AudioCommand,
    graph::{ExecutionUnit, NodeId, Transport},
    modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_parallel_scaling_stress() {
    // 1. Setup Context
    let mut context = OfflineRenderContext::new(44_100.0, 2);
    let sender = context.command_sender();

    // 2. Build a WIDE graph (many nodes in one layer)
    let node_count = 4; // Testing heuristic threshold
    let mut execution_order = Vec::with_capacity(node_count);

    for _ in 0..node_count {
        let id = NodeId::new();
        sender
            .send(AudioCommand::SpawnNode(
                id,
                Box::new(OscillatorNode::default()),
            ))
            .unwrap();
        execution_order.push(ExecutionUnit::Node(id));
    }

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![execution_order],
            definitions: Vec::new(),
        })
        .unwrap();

    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Start transport
    let transport = Transport {
        playing: true,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .unwrap();

    // 3. Measure SEQUENTIAL
    context.state.parallel_enabled = false;
    let start_seq = Instant::now();
    context.render(1.0, |_| {}); // 1 second of audio
    let duration_seq = start_seq.elapsed();

    // 4. Measure PARALLEL
    context.state.parallel_enabled = true;
    let start_par = Instant::now();
    context.render(1.0, |_| {}); // 1 second of audio
    let duration_par = start_par.elapsed();

    println!(
        "WIDE GRAPH ({} nodes): Sequential={:?}, Parallel={:?}, speedup={:.2}x",
        node_count,
        duration_seq,
        duration_par,
        duration_seq.as_secs_f64() / duration_par.as_secs_f64()
    );

    // Verify both modes complete in reasonable time
    assert!(
        duration_seq.as_secs() < 30,
        "Sequential mode took too long: {duration_seq:?}"
    );
    assert!(
        duration_par.as_secs() < 30,
        "Parallel mode took too long: {duration_par:?}"
    );

    // 5. Test SCALE of overhead (SINGLE node in layer)
    let single_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            single_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(single_id)]],
            definitions: Vec::new(),
        })
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    context.state.parallel_enabled = false;
    let start_single_seq = Instant::now();
    context.render(1.0, |_| {});
    let duration_single_seq = start_single_seq.elapsed();

    context.state.parallel_enabled = true;
    let start_single_par = Instant::now();
    context.render(1.0, |_| {});
    let duration_single_par = start_single_par.elapsed();

    println!(
        "SINGLE NODE GRAPH: Sequential={:?}, Parallel={:?}, overhead={:.2}x",
        duration_single_seq,
        duration_single_par,
        duration_single_par.as_secs_f64() / duration_single_seq.as_secs_f64()
    );

    // Verify single-node overhead doesn't exceed 5x (parallel dispatch shouldn't be catastrophically slower)
    let overhead = duration_single_par.as_secs_f64() / duration_single_seq.as_secs_f64();
    assert!(
        overhead < 5.0,
        "Parallel overhead for single node is {overhead:.2}x (should be < 5x)"
    );
}
