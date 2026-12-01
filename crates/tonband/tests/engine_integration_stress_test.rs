#![cfg(feature = "all_modules")]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId, Transport},
    modules::{
        delay::DelayNode, filter_selection::FilterSelectionNode, mixer::MixerNode,
        poly_synth::PolySynthNode, reverb::ReverbNode,
    },
    offline_renderer::OfflineRenderContext,
};

// High-load polyphony + complex routing test
#[test]
fn test_high_load_complex_routing() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    // Spawn nodes
    let num_synths = 5;
    let mut synths = Vec::new();
    let mut execution_order = Vec::new();
    let mut synths_exec = Vec::new();

    for _ in 0..num_synths {
        let synth_id = NodeId::new();
        // Setup poly synth with multiple voices
        sender
            .send(AudioCommand::SpawnNode(
                synth_id,
                Box::new(PolySynthNode::new(16)), // 16 voices per synth
            ))
            .unwrap();
        synths.push(synth_id);
        synths_exec.push(ExecutionUnit::Node(synth_id));

        // trigger notes
        for note in 60u8..76u8 {
            sender
                .send(AudioCommand::InjectMidi(
                    synth_id,
                    vec![tonband::events::TimedMidiEvent {
                        timing: 0,
                        event: tonband::events::MidiEvent::NoteOn {
                            channel: 0,
                            note,
                            velocity: 100.0 / 127.0,
                        },
                    }],
                ))
                .unwrap();
        }
    }
    execution_order.push(synths_exec);

    let delay_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            delay_id,
            Box::new(DelayNode::default()),
        ))
        .unwrap();

    let filter_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            filter_id,
            Box::new(FilterSelectionNode::default()),
        ))
        .unwrap();

    let reverb_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            reverb_id,
            Box::new(ReverbNode::default()),
        ))
        .unwrap();

    let mixer_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            mixer_id,
            Box::new(MixerNode::default()),
        ))
        .unwrap();

    execution_order.push(vec![
        ExecutionUnit::Node(delay_id),
        ExecutionUnit::Node(filter_id),
    ]);
    execution_order.push(vec![ExecutionUnit::Node(reverb_id)]);
    execution_order.push(vec![ExecutionUnit::Node(mixer_id)]);

    // Routing
    let mut wires = Vec::new();
    for (i, &synth_id) in synths.iter().enumerate() {
        if i % 2 == 0 {
            wires.push(RenderWire {
                source: synth_id,
                source_port: 0,
                target: delay_id,
                target_port: 0,
                feedback: false,
            });
        } else {
            wires.push(RenderWire {
                source: synth_id,
                source_port: 0,
                target: filter_id,
                target_port: 0,
                feedback: false,
            });
        }
    }

    wires.push(RenderWire {
        source: delay_id,
        source_port: 0,
        target: reverb_id,
        target_port: 0,
        feedback: false,
    });
    wires.push(RenderWire {
        source: filter_id,
        source_port: 0,
        target: reverb_id,
        target_port: 0,
        feedback: false,
    });

    wires.push(RenderWire {
        source: reverb_id,
        source_port: 0,
        target: mixer_id,
        target_port: 0,
        feedback: false,
    });

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order,
            definitions: Vec::new(),
        })
        .unwrap();

    sender.send(AudioCommand::ForceRebuild).unwrap();
    sender
        .send(AudioCommand::UpdateTransport(Transport {
            playing: true,
            ..Default::default()
        }))
        .unwrap();

    // Render multiple blocks
    for _ in 0..10 {
        let buffer = ctx.render(0.1, |_| {});
        for sample in buffer {
            assert!(sample.is_finite(), "Output must be finite");
        }
    }
}
