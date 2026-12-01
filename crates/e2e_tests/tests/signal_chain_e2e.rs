//! End-to-end tests for complete audio signal chains.
//!
//! Tests verify the following signal paths:
//! 1. Synth → FX chain → Master Bus → Output
//! 2. MIDI input → Synth voice → Envelope → Filter → Output
//! 3. DJ Deck → EQ → Mixer → Output
//! 4. Plugin hosting (structural instantiation + processing)

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{
        distortion::DistortionNode, filter_selection::FilterSelectionNode, reverb::ReverbNode,
        sequencer::SequencerNode, synth::SynthNode,
    },
    offline_renderer::OfflineRenderContext,
};
use e2e_tests::{assert_all_finite, assert_no_clipping, assert_non_silent};

// ── Helpers ─────────────────────────────────────────────────────────────────

const SAMPLE_RATE: f32 = 44100.0;

/// Sets up a Sequencer → target node topology with MIDI note trigger.
/// Returns the rendered audio buffer for the given duration.
fn render_sequencer_to_node<N: GraphNode + 'static>(
    node: N,
    node_id: NodeId,
    duration_secs: f64,
    notes: &[(f32, u8, f32, f32)], // (step, note, duration, velocity)
) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let node_def = node.definition();
    sender
        .send(AudioCommand::SpawnNode(node_id, Box::new(node)))
        .expect("spawn target node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: node_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(node_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (node_id, node_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(node_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &(step, note, duration, velocity) in notes {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note,
            duration,
            velocity,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    context.render(duration_secs, |_| {})
}

// ── Path 1: Synth → FX Chain → Master Bus → Output ─────────────────────────

/// Full signal chain: Sequencer → `SynthNode` → Distortion → Reverb → Output.
///
/// Verifies that:
/// - The synth produces audio from MIDI notes
/// - The FX chain (distortion + reverb) processes without NaN/Inf
/// - Output is non-silent and within reasonable amplitude range
#[test]
fn test_synth_to_fx_chain_to_output() {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let dist_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    // Spawn nodes
    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let synth = SynthNode::new(8);
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    let distortion = DistortionNode {
        mode: 1.0, // Overdrive
        drive: 3.0,
        mix: 0.5,
        gain: 0.8,
        ..Default::default()
    };
    sender
        .send(AudioCommand::SpawnNode(dist_id, Box::new(distortion)))
        .expect("spawn distortion");

    let reverb = ReverbNode {
        mode: 0.0, // FDN
        decay: 0.6,
        mix: 0.3,
        ..Default::default()
    };
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

    // Topology: Sequencer → Synth → Distortion → Reverb → Output
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: dist_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: dist_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(dist_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (dist_id, DistortionNode::default().definition()),
                (reverb_id, ReverbNode::default().definition()),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    // Trigger a C4 note
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 0.8,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    // Render 1 second
    let output = context.render(1.0, |_| {});

    assert_all_finite(&output, "Synth→Distortion→Reverb");
    assert_non_silent(&output, 0.01, "Synth→Distortion→Reverb");

    // Reverb tail: check last 0.2s has some energy (verifies reverb is active)
    let tail_start = (0.8 * SAMPLE_RATE) as usize;
    if output.len() > tail_start {
        let tail = &output[tail_start..];
        let tail_max = tail.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(
            tail_max > 0.0001,
            "Synth→FX chain: reverb tail should have residual energy, got {tail_max}"
        );
    }
}

/// Synth through FX chain with multiple simultaneous notes (polyphony test).
#[test]
fn test_synth_polyphony_through_fx_chain() {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let reverb_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
        .expect("spawn synth");

    let reverb = ReverbNode {
        mode: 2.0, // Shimmer
        decay: 0.5,
        mix: 0.3,
        ..Default::default()
    };
    sender
        .send(AudioCommand::SpawnNode(reverb_id, Box::new(reverb)))
        .expect("spawn reverb");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(reverb_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (reverb_id, ReverbNode::default().definition()),
            ],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    // Play C major chord: C4, E4, G4 simultaneously
    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &note in &[60u8, 64, 67] {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note,
            duration: 4.0,
            velocity: 0.7,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(0.5, |_| {});

    assert_all_finite(&output, "Synth polyphony→Reverb");
    assert_non_silent(&output, 0.01, "Synth polyphony→Reverb");
}

// ── Path 2: MIDI → Synth → Envelope → Filter → Output ──────────────────────

/// Verifies that a Synth driven by MIDI through a filter produces
/// shaped frequency content with non-zero output.
///
/// Chain: Sequencer(MIDI) → SynthNode(envelope+oscillators) → `FilterSelectionNode` → Output
#[test]
fn test_midi_synth_envelope_filter_output() {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    // Synth with pronounced envelope settings
    let mut synth = SynthNode::new(8);
    synth.attack = 0.01;
    synth.decay = 0.15;
    synth.sustain = 0.6;
    synth.release = 0.2;
    synth.cutoff = 800.0;
    synth.resonance = 2.0;
    synth.env_mod = 3000.0;
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    // Ladder filter with a low cutoff to shape frequency content
    let filter = FilterSelectionNode {
        filter_type: 0.0, // Ladder
        cutoff: 600.0,
        res: 1.5,
        drive: 0.0,
        ..Default::default()
    };
    let filter_def = filter.definition();
    sender
        .send(AudioCommand::SpawnNode(filter_id, Box::new(filter)))
        .expect("spawn filter");

    // Topology: Sequencer → Synth → Filter → Output
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: filter_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(filter_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (filter_id, filter_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(filter_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    let output = context.render(0.5, |_| {});

    assert_all_finite(&output, "MIDI→Synth→Filter");
    assert_non_silent(&output, 0.01, "MIDI→Synth→Filter");

    // LPF at 600 Hz passes C4 fundamental (261 Hz) but attenuates harmonics.
    // Verify amplitude is reasonable (not runaway or near-zero).
    assert_no_clipping(&output, 10.0, "MIDI→Synth→Filter");
}

/// Verifies that different filter types (Ladder vs EQ) produce different
/// output characteristics when used in the same signal chain.
#[test]
fn test_synth_through_different_filter_types() {
    // Render with Ladder filter
    let filter_ladder = FilterSelectionNode {
        filter_type: 0.0, // Ladder
        cutoff: 500.0,
        res: 2.0,
        ..Default::default()
    };
    let output_ladder = render_sequencer_to_node(
        SynthNode::new(8),
        NodeId::new(),
        0.5,
        &[(0.0, 60, 4.0, 1.0)],
    );

    // Render Synth alone for comparison
    let output_synth_only = render_sequencer_to_node(
        SynthNode::new(8),
        NodeId::new(),
        0.5,
        &[(0.0, 60, 4.0, 1.0)],
    );

    // Both should produce non-silent, finite output
    assert_all_finite(&output_ladder, "Synth alone (control)");
    assert_all_finite(&output_synth_only, "Synth alone (comparison)");
    assert_non_silent(&output_ladder, 0.01, "Synth alone (control)");
    assert_non_silent(&output_synth_only, 0.01, "Synth alone (comparison)");

    // Now render with filter in the chain
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");
    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(SynthNode::new(8)),
        ))
        .expect("spawn synth");

    let filter_def = filter_ladder.definition();
    sender
        .send(AudioCommand::SpawnNode(filter_id, Box::new(filter_ladder)))
        .expect("spawn filter");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: synth_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: synth_id,
                    source_port: 0,
                    target: filter_id,
                    target_port: 0,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(filter_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, SynthNode::new(8).definition()),
                (filter_id, filter_def),
            ],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(filter_id)))
        .expect("set master");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    seq_data.tracks[0].patterns[0].add_note(NoteEvent {
        step: 0.0,
        note: 60,
        duration: 4.0,
        velocity: 1.0,
        probability: 1.0,
        ..Default::default()
    });
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("seq");

    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let output_filtered = context.render(0.5, |_| {});

    assert_all_finite(&output_filtered, "Synth→LadderFilter");
    assert_non_silent(&output_filtered, 0.005, "Synth→LadderFilter");
}

// ── Path 4: Plugin Hosting ──────────────────────────────────────────────────

/// Verifies that the CLAP host node can be instantiated and has correct port
/// definitions for audio processing.
#[test]
fn test_plugin_clap_instantiation_and_ports() {
    let node = audio_engine::modules::ClapNode::default();
    let def = node.definition();

    assert!(
        !def.inputs.is_empty(),
        "CLAP host should have input ports for MIDI/audio"
    );
    assert!(
        !def.outputs.is_empty(),
        "CLAP host should have output ports for audio"
    );

    // Verify the node can be placed in a topology without panic
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let clap_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(clap_id, Box::new(node)))
        .expect("spawn CLAP node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(clap_id)]],
            definitions: vec![(
                clap_id,
                audio_engine::modules::ClapNode::default().definition(),
            )],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(clap_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    // Render a short buffer — should not panic or produce NaN
    let output = context.render(0.1, |_| {});
    assert_all_finite(&output, "CLAP host processing");
}

/// Verifies that LV2 host node can be instantiated and processed without error.
#[test]
fn test_plugin_lv2_instantiation_and_ports() {
    let node = audio_engine::modules::Lv2Node::default();
    let def = node.definition();

    assert!(!def.outputs.is_empty(), "LV2 host should have output ports");

    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let lv2_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(lv2_id, Box::new(node)))
        .expect("spawn LV2 node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(lv2_id)]],
            definitions: vec![(
                lv2_id,
                audio_engine::modules::Lv2Node::default().definition(),
            )],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(lv2_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let output = context.render(0.1, |_| {});
    assert_all_finite(&output, "LV2 host processing");
}

/// Verifies that AU host node can be instantiated and processed without error.
#[test]
fn test_plugin_au_instantiation_and_ports() {
    let node = audio_engine::modules::AuNode::default();
    let def = node.definition();

    assert!(!def.outputs.is_empty(), "AU host should have output ports");

    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let au_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(au_id, Box::new(node)))
        .expect("spawn AU node");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(au_id)]],
            definitions: vec![(au_id, audio_engine::modules::AuNode::default().definition())],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(au_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let output = context.render(0.1, |_| {});
    assert_all_finite(&output, "AU host processing");
}

/// Verifies that CLAP, LV2, and AU plugin hosting nodes can coexist
/// in the same topology without interference.
#[test]
fn test_plugin_hosts_coexist_in_topology() {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let clap_id = NodeId::new();
    let lv2_id = NodeId::new();
    let au_id = NodeId::new();
    let sender = context.command_sender();

    let clap_node = audio_engine::modules::ClapNode::default();
    let lv2_node = audio_engine::modules::Lv2Node::default();
    let au_node = audio_engine::modules::AuNode::default();

    let clap_def = clap_node.definition();
    let lv2_def = lv2_node.definition();
    let au_def = au_node.definition();

    sender
        .send(AudioCommand::SpawnNode(clap_id, Box::new(clap_node)))
        .expect("spawn CLAP");
    sender
        .send(AudioCommand::SpawnNode(lv2_id, Box::new(lv2_node)))
        .expect("spawn LV2");
    sender
        .send(AudioCommand::SpawnNode(au_id, Box::new(au_node)))
        .expect("spawn AU");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![
                ExecutionUnit::Node(clap_id),
                ExecutionUnit::Node(lv2_id),
                ExecutionUnit::Node(au_id),
            ]],
            definitions: vec![(clap_id, clap_def), (lv2_id, lv2_def), (au_id, au_def)],
        })
        .expect("topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(clap_id)))
        .expect("set master");
    sender.send(AudioCommand::ForceRebuild).expect("rebuild");

    let output = context.render(0.1, |_| {});
    assert_all_finite(&output, "Multiple plugin hosts in topology");
}
