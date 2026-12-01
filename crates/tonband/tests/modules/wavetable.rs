use tonband::{graph::GraphNode, modules::wavetable::WavetableNode};

use crate::harness::TestHarness;

#[test]
fn test_wavetable_node() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = WavetableNode::default();

    node.set_parameter("freq", harness.create_control(440.0));
    node.set_parameter("morph", harness.create_control(0.0)); // Sine

    let outputs = harness.process(&mut node, vec![], 441);
    assert!(!TestHarness::is_silent(&outputs[0]));

    let data = TestHarness::get_audio_data(&outputs[0]);
    let max = data.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(max > 0.5, "Wavetable should generate output");
}

#[test]
fn test_wavetable_parameters() {
    let mut node = WavetableNode::default();

    node.set_parameter("morph", tonband::graph::DataValue::Control(0.5));
    if let Some(tonband::graph::DataValue::Control(v)) = node.get_parameter("morph") {
        assert_eq!(v, 0.5);
    } else {
        panic!("Failed to get morph parameter");
    }
}

#[test]
fn bench_wavetable() {
    use std::time::Instant;
    let mut harness = TestHarness::new();
    let mut node = WavetableNode::default();

    node.set_parameter("freq", harness.create_control(440.0));
    node.set_parameter("morph", harness.create_control(0.5));

    let iters = 10_000;
    let frames = 64;

    let start = Instant::now();
    for _ in 0..iters {
        harness.process(&mut node, vec![], frames);
    }
    let duration = start.elapsed();

    let avg_ns = duration.as_secs_f64() * 1e9 / f64::from(iters);
    println!("Benchmarking WavetableNode...");
    println!("{iters} blocks processed in {duration:?}");
    println!("Average time per 64-frame block: {avg_ns:.2} ns");
    println!(
        "Average time per sample: {:.2} ns",
        avg_ns / f64::from(frames as u32)
    );
}
