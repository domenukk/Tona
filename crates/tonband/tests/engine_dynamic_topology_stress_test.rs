#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId, Transport},
    modules::{
        delay::DelayNode, filter_selection::FilterSelectionNode, mixer::MixerNode,
        poly_synth::PolySynthNode,
    },
    offline_renderer::OfflineRenderContext,
};

#[test]
fn test_dynamic_topology_stress() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    // Spawn mixer
    let mixer_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            mixer_id,
            Box::new(MixerNode::default()),
        ))
        .unwrap();

    let execution_order = vec![vec![ExecutionUnit::Node(mixer_id)]];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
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

    let mut synths = Vec::new();
    let mut fxs = Vec::new();

    // Render loop while dynamically adding/removing nodes and changing topology
    for i in 0_usize..20 {
        // Add a synth every 2 steps
        if i % 2 == 0 {
            let synth_id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(
                    synth_id,
                    Box::new(PolySynthNode::new(4)),
                ))
                .unwrap();
            synths.push(synth_id);

            // Add note
            sender
                .send(AudioCommand::InjectMidi(
                    synth_id,
                    vec![tonband::events::TimedMidiEvent {
                        timing: 0,
                        event: tonband::events::MidiEvent::NoteOn {
                            channel: 0,
                            note: 60 + (i % 24) as u8,
                            velocity: 100.0 / 127.0,
                        },
                    }],
                ))
                .unwrap();
        }

        // Add an FX every 3 steps
        if i % 3 == 0 {
            let fx_id = NodeId::new();
            if i % 2 == 0 {
                sender
                    .send(AudioCommand::SpawnNode(
                        fx_id,
                        Box::new(DelayNode::default()),
                    ))
                    .unwrap();
            } else {
                sender
                    .send(AudioCommand::SpawnNode(
                        fx_id,
                        Box::new(FilterSelectionNode::default()),
                    ))
                    .unwrap();
            }
            fxs.push(fx_id);
        }

        // Rebuild topology with new nodes
        let mut wires = Vec::new();
        let mut new_exec_order = Vec::new();

        // Synths in first layer
        if !synths.is_empty() {
            new_exec_order.push(synths.iter().map(|&id| ExecutionUnit::Node(id)).collect());
        }

        // FXs in second layer
        if !fxs.is_empty() {
            new_exec_order.push(fxs.iter().map(|&id| ExecutionUnit::Node(id)).collect());
        }

        // Mixer in third layer
        new_exec_order.push(vec![ExecutionUnit::Node(mixer_id)]);

        // Connect synths to FXs or Mixer
        for (j, &synth_id) in synths.iter().enumerate() {
            if fxs.is_empty() {
                wires.push(RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: 0,
                    feedback: false,
                });
            } else {
                // Connect to an FX
                let fx_idx = j % fxs.len();
                wires.push(RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: fxs[fx_idx],
                    target_port: 0,
                    feedback: false,
                });
            }
        }

        // Connect FXs to Mixer
        for &fx_id in &fxs {
            wires.push(RenderWire {
                source: fx_id,
                source_port: 0,
                target: mixer_id,
                target_port: 0,
                feedback: false,
            });
        }

        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires,
                execution_order: new_exec_order,
                definitions: Vec::new(),
            })
            .unwrap();

        // Render buffer
        let buffer = ctx.render(0.05, |_| {});
        for sample in buffer {
            assert!(sample.is_finite(), "Output must be finite");
        }
    }
}
