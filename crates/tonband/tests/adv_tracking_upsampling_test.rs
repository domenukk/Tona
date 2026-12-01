#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

use rtrb::RingBuffer;
use tonband::{
    commands::AudioCommand,
    graph::{NodeId, SendProducer, Transport},
    modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn adv_test_internal_tracking_tap_upsample() {
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    let osc_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    // Test RESAMPLING (48k -> 192k)
    let (p2, c2) = RingBuffer::new(960_000);
    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc_id,
            port_name: "out".into(),
            producer: SendProducer(p2),
            target_rate: Some(192_000.0), // Upsample to 192k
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

    // Render 1.0s. At 192k stereo, we expect ~192_000 * 2 = 384_000 samples
    context.render(1.0, |_| {});

    let tapped_samples = c2.slots();
    println!(
        "Resampled tapped samples (1.0s at 192k stereo): {tapped_samples} vs expected ~384_000"
    );

    // It should have exactly 1.0 * 192_000 * 2 samples
    assert!(
        tapped_samples > 380_000,
        "Expected >380_000 samples, but got {tapped_samples}"
    );
}
