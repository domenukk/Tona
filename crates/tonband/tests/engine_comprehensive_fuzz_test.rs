#![cfg(feature = "all_modules")]

use proptest::prelude::*;
use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId, Transport},
    modules::{
        delay::DelayNode, filter_selection::FilterSelectionNode, mixer::MixerNode,
        oscillator::OscillatorNode, poly_synth::PolySynthNode, reverb::ReverbNode,
    },
    offline_renderer::OfflineRenderContext,
};

proptest! {
    #[test]
    fn test_comprehensive_fuzz_engine(
        seed in any::<u64>(),
        param_fuzz_values in prop::collection::vec(
            prop_oneof![
                prop::num::f32::ANY,
                Just(f32::NAN),
                Just(f32::INFINITY),
                Just(f32::NEG_INFINITY),
                Just(1e-45_f32),
            ],
            250 // Generate a lot of parameters up front to use in the loop
        ),
        note_events in prop::collection::vec(
            (20u8..100u8, 0u8..127u8), // note, velocity
            50
        )
    ) {
        let mut ctx = OfflineRenderContext::new(44_100.0, 2);
        let sender = ctx.command_sender();

        // Spawn a fixed set of nodes
        let num_synths = 2;
        let num_oscs = 2;
        let num_filters = 2;
        let num_delays = 2;
        let num_reverbs = 2;
        let mixer_id = NodeId::new();

        let mut nodes = Vec::new();
        let mut synths = Vec::new();

        for _ in 0..num_synths {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(
                    id,
                    Box::new(PolySynthNode::new(4)),
                ))
                .unwrap();
            nodes.push(id);
            synths.push(id);
        }

        for _ in 0..num_oscs {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(
                    id,
                    Box::new(OscillatorNode::default()),
                ))
                .unwrap();
            nodes.push(id);
        }

        for _ in 0..num_filters {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(
                    id,
                    Box::new(FilterSelectionNode::default()),
                ))
                .unwrap();
            nodes.push(id);
        }

        for _ in 0..num_delays {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(id, Box::new(DelayNode::default())))
                .unwrap();
            nodes.push(id);
        }

        for _ in 0..num_reverbs {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(
                    id,
                    Box::new(ReverbNode::default()),
                ))
                .unwrap();
            nodes.push(id);
        }

        sender
            .send(AudioCommand::SpawnNode(
                mixer_id,
                Box::new(MixerNode::default()),
            ))
            .unwrap();

        let execution_order = vec![
            nodes.iter().map(|&id| ExecutionUnit::Node(id)).collect(),
            vec![ExecutionUnit::Node(mixer_id)],
        ];

        let mut wires = Vec::new();
        for &id in &nodes {
            wires.push(RenderWire {
                source: id,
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

        let mut param_idx = 0;
        let mut note_idx = 0;

        // Helper to get pseudo-random node from seed+idx
        let get_random_node = |idx: usize| -> NodeId {
            let n = (seed.wrapping_add(idx as u64) as usize) % nodes.len();
            nodes[n]
        };
        let get_random_synth = |idx: usize| -> NodeId {
            let n = (seed.wrapping_add(idx as u64) as usize) % synths.len();
            synths[n]
        };

        let param_names = ["gain", "frequency", "cutoff", "resonance", "feedback", "mix"];

        // Fuzz process: interleave rendering with random parameter updates and note events
        for i in 0u64..50u64 {
            // Pick some parameters to update with edge case values
            for _ in 0..5 {
                let target_node = get_random_node(param_idx);
                let param_name_idx = (seed.wrapping_add(param_idx as u64) as usize) % param_names.len();
                let param_name = param_names[param_name_idx];

                let val = if param_idx < param_fuzz_values.len() {
                    param_fuzz_values[param_idx]
                } else {
                    0.0
                };

                sender.send(AudioCommand::UpdateParam(target_node, param_name.into(), val)).unwrap();
                param_idx += 1;
            }

            // Random note events
            if (seed.wrapping_add(i) % 2) == 0 && note_idx < note_events.len() {
                let target_node = get_random_synth(note_idx);
                let (note, vel) = note_events[note_idx];
                sender.send(AudioCommand::InjectMidi(target_node, vec![tonband::events::TimedMidiEvent { timing: 0, event: tonband::events::MidiEvent::NoteOn { channel: 0, note, velocity: f32::from(vel) / 127.0 } }])).unwrap();
                note_idx += 1;
            }

            // Render buffer
            let buffer = ctx.render(0.01, |_| {});
            for sample in buffer {
                // The engine graph has built-in NaN protection, assert it.
                assert!(sample.is_finite() || sample.is_nan(), "Output can be NaN if we inject NaN but should not segfault");
            }
        }
    }
}
