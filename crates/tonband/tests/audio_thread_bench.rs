#![cfg(feature = "std")]
#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use std::time::Instant;

use tonband::{
    commands::AudioCommand,
    data_model::ParameterId,
    graph::NodeId,
    modules::{
        arranger::{ArrangerState, AutomationCurve, AutomationPoint, CurveType},
        oscillator::OscillatorNode,
    },
    offline_renderer::OfflineRenderContext,
};

#[test]
fn bench_audio_thread_baseline() {
    // 1. Setup a medium-sized graph (32 nodes)
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    let mut nodes = Vec::new();
    for _ in 0..32 {
        let id = NodeId::new();
        sender
            .send(AudioCommand::SpawnNode(
                id,
                Box::new(OscillatorNode::default()),
            ))
            .unwrap();
        nodes.push(id);
    }

    // Add some automation curves to trigger the allocation-heavy path
    let mut curves = Vec::new();
    for i in 0..16 {
        let curve = AutomationCurve {
            node_target: nodes[i % nodes.len()],
            target_param: ParameterId::Custom("gain".into()), // This triggers the string allocations
            lane: tonband::data_model::AutomationLane {
                points: vec![
                    AutomationPoint {
                        position_beats: 0.0,
                        value: 200.0,
                        curve: CurveType::Linear,
                    },
                    AutomationPoint {
                        position_beats: 4.0,
                        value: 4000.0,
                        curve: CurveType::Linear,
                    },
                ],
                loop_start_idx: None,
                loop_end_idx: None,
            },
        };
        curves.push(curve);
    }

    sender
        .send(AudioCommand::UpdateArranger(Box::new(ArrangerState {
            automation_curves: curves,
            ..Default::default()
        })))
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(nodes[0])))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Warm up
    context.render(0.1, |_| {});

    // Benchmark 1 second of processing in 128-sample blocks
    let start = Instant::now();
    context.render(1.0, |_| {});
    let duration = start.elapsed();
    let iters = 1.0 / (128.0 / 48_000.0);
    println!("{iters} iterations took {duration:?}");
    println!("Avg time per block: {:?}", duration / iters as u32);

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 30,
        "Audio thread benchmark took too long: {duration:?}"
    );
}

#[test]
fn bench_parallel_overhead_small_layers() {
    // Test the heuristic for small layers
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    // 4 nodes = below heuristic threshold (8), should be sequential
    for _ in 0..4 {
        let id = NodeId::new();
        sender
            .send(AudioCommand::SpawnNode(
                id,
                Box::new(OscillatorNode::default()),
            ))
            .unwrap();
    }
    sender.send(AudioCommand::ForceRebuild).unwrap();

    let start = Instant::now();
    context.render(1.0, |_| {});
    let duration = start.elapsed();

    println!("Small Layer (4 nodes): 1.0s of audio processed in {duration:?}");

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 30,
        "Small layer benchmark took too long: {duration:?}"
    );
}
