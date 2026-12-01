use std::time::Instant;

use bevy::prelude::*;
use tonarack::{
    audio::{backend::*, graph::*},
    modules::oscillator::OscillatorNode,
};

#[test]
fn bench_wide_layer_performance() {
    let (monitor_tx, _) = crossbeam_channel::unbounded();
    let mut state = AudioThreadState::new(2, 44100.0).with_monitor(monitor_tx);

    // Pre-warm pool additional times for large graph
    state.pool.prewarm();
    state.pool.prewarm();

    let count = 2000;

    println!("Setting up {count} parallel oscillators...");

    let mut wide_layer = Vec::with_capacity(count);
    for _ in 0..count {
        let id = NodeId::default();
        let dense_id = state.nodes.len();
        state.nodes.push(Some(Box::new(OscillatorNode::default())));
        state.node_id_to_dense.insert(id.into(), dense_id);
        state.dense_to_id.push(id.into());
        wide_layer.push(audio_engine::graph::RenderExecutionUnit::Node(dense_id));
    }

    // Push ONE huge layer
    state.topology_execution_order.push(wide_layer);

    let mut output = vec![0.0; 512 * 2];
    let (_tx, rx) = crossbeam_channel::unbounded();

    println!("Warming up...");
    for _ in 0..10 {
        state.process(&mut output, None, &rx);
    }

    println!("Benchmarking...");
    let start = Instant::now();
    let iters = 100;
    for _ in 0..iters {
        state.process(&mut output, None, &rx);
    }
    let duration = start.elapsed();
    println!("{iters} iterations took {duration:?}");
    println!("Avg time per block: {:.4?}", duration / iters);
    println!(
        "Time per oscillator: {:.4?}",
        (duration / iters) / count as u32
    );
}
