#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
    modules::synth::SynthNode,
};

#[test]
fn bench_optimized_synth() {
    let mut synth = SynthNode::new(8);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        active_take: None,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        hardware_input: None,
        channels: 2,
        sample_rate: 44_100.0,
        ..Default::default()
    };

    // Trigger 12 voices (max capacity)
    for i in 0..12 {
        synth.trigger(60 + i, 0);
    }

    let iters = 10_000;
    let frames = 64;

    println!("Benchmarking Optimized SynthNode with 12 voices (Release)...");
    let start = Instant::now();
    for _ in 0..iters {
        let inputs = DataBatch::new(Vec::new());
        let output = synth.process_buffer(inputs, frames, &mut pool, &context);
        pool.return_data_batch(output);
    }
    let duration = start.elapsed();

    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(iters);
    println!("{iters} blocks processed in {duration:?}");
    println!("Average time per 64-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / f64::from(u32::try_from(frames).expect("u32 out of bounds"))
    );

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 30,
        "SynthNode benchmark took too long: {duration:?}"
    );
}
