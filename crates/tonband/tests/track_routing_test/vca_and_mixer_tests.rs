use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{ExecutionUnit, NodeId},
};

use crate::common::{ConstantDcNode, DummyCmdReceiver};

#[test]
fn test_vca_group_scaling() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track_out_id = NodeId::new();
    let track_id = 1;
    let vca_group_id = 10;

    // Track outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Define Track output node
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id,
            input: None,
            output_node: Some(track_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    // Setup VCA group
    state.track_vca_groups.insert(track_id, vca_group_id);
    state.vca_groups.insert(
        vca_group_id,
        tonband::track::VcaGroup {
            id: vca_group_id,
            name: "VCA 1".into(),
            volume: 0.5,
            mute: false,
        },
    );

    // Set Master Output to Track's output node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(track_out_id)));

    // Update Topology
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![vec![ExecutionUnit::Node(track_out_id)]],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        let expected = 0.5;
        assert!(
            (*sample - expected).abs() < 0.001,
            "VCA scaling failed, expected {expected}, got {sample}"
        );
    }
}

#[test]
fn test_vca_group_scaling_multiple_tracks() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_out_id = NodeId::new();
    let track3_out_id = NodeId::new(); // Unassigned track
    let target_node_id = NodeId::new();
    let alt_target_node_id = NodeId::new();

    let vca_group_id = 10;

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Track 2 outputs +0.5
    state.handle_command(AudioCommand::SpawnNode(
        track2_out_id,
        Box::new(ConstantDcNode {
            value: 0.5,
            is_source: true,
        }),
    ));

    // Track 3 outputs +0.25 (Not in VCA)
    state.handle_command(AudioCommand::SpawnNode(
        track3_out_id,
        Box::new(ConstantDcNode {
            value: 0.25,
            is_source: true,
        }),
    ));

    // Target node 1 adds +0.0 to its input
    state.handle_command(AudioCommand::SpawnNode(
        target_node_id,
        Box::new(ConstantDcNode {
            value: 0.0,
            is_source: false,
        }),
    ));

    // Target node 2 adds +0.0 to its input
    state.handle_command(AudioCommand::SpawnNode(
        alt_target_node_id,
        Box::new(ConstantDcNode {
            value: 0.0,
            is_source: false,
        }),
    ));

    // Define Track 1 output node
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                target_node_id,
                "input".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Define Track 2 output node
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: None,
            output_node: Some(track2_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                target_node_id,
                "input".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Define Track 3 output node
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 3,
            input: None,
            output_node: Some(track3_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                alt_target_node_id,
                "input".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Setup VCA group
    state.track_vca_groups.insert(1, vca_group_id);
    state.track_vca_groups.insert(2, vca_group_id);
    state.vca_groups.insert(
        vca_group_id,
        tonband::track::VcaGroup {
            id: vca_group_id,
            name: "VCA 1".into(),
            volume: 0.5,
            mute: false,
        },
    );

    // Set Master Output to Target Node 1 so we can hear Tracks 1 & 2
    state.handle_command(AudioCommand::SetMasterOutput(Some(target_node_id)));

    // Use GraphScheduler to compute execution order automatically!
    let implicit_wires = state.get_implicit_wires();
    assert_eq!(implicit_wires.len(), 3);

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![
        track1_out_id,
        track2_out_id,
        track3_out_id,
        target_node_id,
        alt_target_node_id,
    ];
    scheduler.analyze_graph(&nodes, &implicit_wires);

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: scheduler.execution_order.clone(),
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer1 = vec![0.0f32; 128];

    state.process(&mut out_buffer1, None, &dummy_rx);

    // Verify mixed and VCA-scaled output for Tracks 1 & 2

    // Switch to target_node2 to test Track 3 (advance past 5 ms = 220-frame hot-swap crossfade)
    state.handle_command(AudioCommand::SetMasterOutput(Some(alt_target_node_id)));
    let mut out_buffer2 = vec![0.0f32; 128];
    for _ in 0..5 {
        state.process(&mut out_buffer2, None, &dummy_rx);
    }

    for sample in &out_buffer1 {
        let expected = 0.75;
        assert!(
            (*sample - expected).abs() < 0.001,
            "Multiple tracks VCA scaling failed, expected {expected}, got {sample}"
        );
    }

    for sample in &out_buffer2 {
        let expected = 0.25;
        assert!(
            (*sample - expected).abs() < 0.001,
            "Unassigned track VCA scaling failed, expected {expected}, got {sample}"
        );
    }
}

#[test]
fn test_vca_commands() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    // Create a VCA group
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 1,
        volume: 0.5,
        mute: false,
    });

    assert!(state.vca_groups.contains_key(&1));
    let group = state.vca_groups.get(&1).unwrap();
    assert_eq!(group.volume, 0.5);
    assert!(!group.mute);

    // Update the same VCA group
    state.handle_command(AudioCommand::UpdateVcaGroup {
        vca_group_id: 1,
        volume: 0.75,
        mute: true,
    });

    let group = state.vca_groups.get(&1).unwrap();
    assert_eq!(group.volume, 0.75);
    assert!(group.mute);

    // Assign a track to the VCA group
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 100,
        vca_group_id: Some(1),
    });

    assert_eq!(state.track_vca_groups.get(&100), Some(&1));

    // Remove the track from the VCA group
    state.handle_command(AudioCommand::AssignTrackToVcaGroup {
        track_id: 100,
        vca_group_id: None,
    });

    assert!(!state.track_vca_groups.contains_key(&100));
}

#[test]
fn test_pre_post_fader_send() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let return_track_id = NodeId::new();
    let track_id = 1;
    let vca_group_id = 10;

    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    state.handle_command(AudioCommand::SpawnNode(
        return_track_id,
        Box::new(ConstantDcNode {
            value: 0.0,
            is_source: false,
        }),
    ));

    state.vca_groups.insert(
        vca_group_id,
        tonband::track::VcaGroup {
            id: vca_group_id,
            name: "VCA 1".into(),
            volume: 0.5,
            mute: false,
        },
    );
    state.track_vca_groups.insert(track_id, vca_group_id);

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: Some(vec![tonband::track::SendRouting {
                target_node: return_track_id,
                target_port: "input".into(),
                amount: 1.0,
                post_fx: true,
                post_fader: true,
                gain_node_id: None,
            }]),
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: None,
            output_node: Some(return_track_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::SetMasterOutput(Some(return_track_id)));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(return_track_id)],
        ],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];

    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        assert!(
            (*sample - 0.5).abs() < 0.01,
            "Post-fader send failed: expected 0.5 (scaled by VCA volume 0.5), got {sample}"
        );
    }

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: Some(vec![tonband::track::SendRouting {
                target_node: return_track_id,
                target_port: "input".into(),
                amount: 1.0,
                post_fx: true,
                post_fader: false,
                gain_node_id: None,
            }]),
        },
    )));

    out_buffer.fill(0.0);
    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        assert!(
            *sample > 0.7,
            "Pre-fader send failed, expected > 0.7, got {sample}"
        );
    }
}

#[test]
fn test_mixer_channels_resize() {
    let mut state = tonband::engine::AudioThreadState::new(2, 44_100.0);

    let mixer_node_id = tonband::graph::NodeId::new();
    let track_out_id = tonband::graph::NodeId::new();

    // Spawn MixerNode with default 18 channels
    state.handle_command(AudioCommand::SpawnNode(
        mixer_node_id,
        Box::new(tonband::modules::mixer::MixerNode::default()),
    ));

    // Resize to 20 channels
    let msg = tonband::modules::mixer::UpdateMixerChannels { channels: 20 };
    state.handle_command(AudioCommand::SendNodeMessage(
        mixer_node_id,
        tonband::graph::GraphMessage::Custom(std::sync::Arc::new(msg)),
    ));

    // Force message processing
    let dummy_rx = DummyCmdReceiver;
    let mut tmp_buffer = vec![0.0f32; 128];
    state.process(&mut tmp_buffer, None, &dummy_rx);

    // Spawn a source node
    state.handle_command(AudioCommand::SpawnNode(
        track_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Define Track 1 output node to Mixer in19
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                mixer_node_id,
                "in19".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Set Master Output to Mixer Node
    state.handle_command(AudioCommand::SetMasterOutput(Some(mixer_node_id)));

    // Construct manual wire to bypass stale definition lookup
    let manual_wires = vec![tonband::graph::Wire {
        output_node: track_out_id,
        output_port: 0,
        input_node: mixer_node_id,
        input_port: 22, // 3 static ports + 19 (channel 19 in19)
    }];

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![track_out_id, mixer_node_id];
    scheduler.analyze_graph(&nodes, &manual_wires);

    let render_wires: Vec<tonband::commands::RenderWire> = manual_wires
        .into_iter()
        .map(|w| tonband::commands::RenderWire {
            source: w.output_node,
            source_port: w.output_port,
            target: w.input_node,
            target_port: w.input_port,
            feedback: false,
        })
        .collect();

    let mixer_dense_id = *state.node_id_to_dense.get(&mixer_node_id).unwrap();
    let mixer_def = state.nodes[mixer_dense_id].as_ref().unwrap().definition();

    let mut execution_order = scheduler.execution_order.clone();
    // Flatten chains to nodes to bypass JIT
    for layer in &mut execution_order {
        let mut new_layer = Vec::new();
        for unit in layer.drain(..) {
            match unit {
                tonband::graph::ExecutionUnit::Node(id) => {
                    new_layer.push(tonband::graph::ExecutionUnit::Node(id));
                }
                tonband::graph::ExecutionUnit::Chain(chain) => {
                    for id in chain {
                        new_layer.push(tonband::graph::ExecutionUnit::Node(id));
                    }
                }
            }
        }
        *layer = new_layer;
    }

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: render_wires,
        execution_order,
        definitions: vec![(mixer_node_id, mixer_def)],
    });
    state.pending_rebuild = true;

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];

    // Process a few blocks
    for _ in 0..40 {
        state.process(&mut out_buffer, None, &dummy_rx);
    }

    // Verify output is non-zero
    let sample = out_buffer[0];
    assert!(sample > 0.0, "Mixer resize failed, got {sample}");
}
