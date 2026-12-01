#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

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
fn bench_high_fidelity_128_nodes() {
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    // 1. Setup a large graph (128 nodes)
    let mut nodes = Vec::with_capacity(128);
    for _ in 0..128 {
        let id = NodeId::new();
        sender
            .send(AudioCommand::SpawnNode(
                id,
                Box::new(OscillatorNode::default()),
            ))
            .unwrap();
        nodes.push(id);
    }

    // 2. Add 64 automation curves
    let mut curves = Vec::with_capacity(64);
    for i in 0..64 {
        let curve = AutomationCurve {
            node_target: nodes[i % nodes.len()],
            target_param: ParameterId::Custom("gain".into()),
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

    // 3. Connect nodes to master in layers if possible, but for baseline, just let them exist
    sender
        .send(AudioCommand::SetMasterOutput(Some(nodes[0])))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 4. Initial render to warm up and ensure rebuild completes
    context.render(0.1, |_| {});

    // 5. Benchmark 5 seconds of audio
    println!("Benchmarking 128 nodes with 64 automation curves...");
    let start = Instant::now();
    context.render(5.0, |_| {});
    let duration = start.elapsed();

    let audio_duration_ms = 5000.0;
    let render_ms = duration.as_secs_f64() * 1000.0;
    let load = (render_ms / audio_duration_ms) * 100.0;

    println!(
        "High Fidelity Result: 5.0s of audio (128 nodes + 64 curves) processed in {duration:?}"
    );
    println!("Real-time Load: {load:.2}%");

    // Verify benchmark completed in reasonable time
    assert!(
        duration.as_secs() < 60,
        "High-fidelity benchmark took too long: {duration:?}"
    );
}
