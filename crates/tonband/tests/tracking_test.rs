#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

use rtrb::RingBuffer;
use tonband::{
    commands::AudioCommand,
    graph::{NodeId, SendProducer, Transport},
    modules::oscillator::OscillatorNode,
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_internal_tracking_tap() {
    // 1. Setup Context
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    // 2. Spawn a Node
    let osc_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    // 3. Add a Tracking Tap to the "out" port
    let (producer, consumer) = RingBuffer::new(96_000); // 1s of stereo at 48k
    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc_id,
            port_name: "out".into(),
            producer: SendProducer(producer),
            target_rate: None, // No resampling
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

    // 4. Render 0.1s
    context.render(0.1, |_| {});

    println!("Tapped samples: {}", consumer.slots());
    assert!(consumer.slots() > 0);

    // 6. Test RESAMPLING (48k -> 24k)
    let (p2, c2) = RingBuffer::new(96_000);
    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc_id,
            port_name: "out".into(),
            producer: SendProducer(p2),
            target_rate: Some(24_000.0), // Resample to 24k
        })
        .unwrap();

    context.render(0.1, |_| {});
    println!(
        "Resampled tapped samples (0.1s at 24k stereo): {}",
        c2.slots()
    );

    assert!(c2.slots() > 0);
}
