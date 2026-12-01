#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

use rtrb::RingBuffer;
use tonband::{
    commands::AudioCommand,
    graph::{NodeId, SendProducer, Transport},
    modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn adv_test_internal_tracking_tap_mono() {
    let mut context = OfflineRenderContext::new(48_000.0, 1);
    let sender = context.command_sender();

    let osc_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    let (p2, c2) = RingBuffer::new(960_000);
    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc_id,
            port_name: "out".into(), // Oscillator's out port is mono
            producer: SendProducer(p2),
            target_rate: Some(48_000.0), // Resample to same rate just to trigger resampler
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(osc_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // Start transport
    sender
        .send(AudioCommand::UpdateTransport(Transport {
            playing: true,
            recording: true,
            ..Default::default()
        }))
        .unwrap();

    context.render(0.1, |_| {}); // Render 0.1s

    // We expect ~4800 samples out (0.1s * 48000Hz * 1 channel), but the resampler
    // has internal buffering/latency that causes slightly fewer output samples.
    let tapped_samples = c2.slots();
    let expected = 4800usize; // 0.1s * 48000Hz * 1 channel

    assert!(
        tapped_samples <= expected,
        "Tracking tap produced more samples than expected: got {tapped_samples}, expected <={expected}",
    );
    assert!(
        expected - tapped_samples < 128,
        "Tracking tap sample count too far from expected: got {tapped_samples}, expected ~{expected}",
    );
}
