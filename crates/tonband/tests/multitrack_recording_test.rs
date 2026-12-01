#![cfg(all(feature = "std", any(feature = "all_modules", feature = "aot-exports")))]

use rtrb::RingBuffer;
use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId, SendProducer, Transport},
    modules::{mixer::MixerNode, oscillator::OscillatorNode},
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_multitrack_recording_taps() {
    // 1. Setup Context
    let mut context = OfflineRenderContext::new(48_000.0, 2);
    let sender = context.command_sender();

    // 2. Spawn Nodes
    let osc1_id = NodeId::new();
    let osc2_id = NodeId::new();
    let mixer_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            osc1_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            osc2_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();

    // Mixer defaults to 18 channels, so in0 and in1 should be valid.
    sender
        .send(AudioCommand::SpawnNode(
            mixer_id,
            Box::new(MixerNode::default()),
        ))
        .unwrap();

    // 3. Wire them up
    let wires = vec![
        RenderWire {
            source: osc1_id,
            source_port: 0, // "out"
            target: mixer_id,
            target_port: 0, // "in0"
            feedback: false,
        },
        RenderWire {
            source: osc2_id,
            source_port: 0, // "out"
            target: mixer_id,
            target_port: 1, // "in1"
            feedback: false,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(osc1_id)],
                vec![ExecutionUnit::Node(osc2_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![],
        })
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(mixer_id)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();

    // 4. Add Tracking Taps
    let (p1, c1) = RingBuffer::new(96_000);
    let (p2, c2) = RingBuffer::new(96_000);

    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc1_id,
            port_name: "out".into(),
            producer: SendProducer(p1),
            target_rate: None,
        })
        .unwrap();

    sender
        .send(AudioCommand::AddTrackingTap {
            node_id: osc2_id,
            port_name: "out".into(),
            producer: SendProducer(p2),
            target_rate: None,
        })
        .unwrap();

    // Start transport
    sender
        .send(AudioCommand::UpdateTransport(Transport {
            playing: true,
            recording: true,
            ..Default::default()
        }))
        .unwrap();

    // 5. Render 0.1s
    context.render(0.1, |_| {});

    // 6. Verify both taps got data
    println!("Tap 1 samples: {}", c1.slots());
    println!("Tap 2 samples: {}", c2.slots());

    assert!(c1.slots() > 0, "Tap 1 should have recorded data");
    assert!(c2.slots() > 0, "Tap 2 should have recorded data");

    // 0.1s at 48_000 stereo = 4800 frames * 2 = 9600 samples
    // Let's use a loose bound to avoid strict equality failures due to block sizes
    assert!(
        c1.slots() >= 9000,
        "Tap 1 should have close to 9600 samples"
    );
    assert!(
        c2.slots() >= 9000,
        "Tap 2 should have close to 9600 samples"
    );
}
