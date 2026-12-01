use tonband::{
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{ExecutionUnit, NodeId},
    track::TrackInputRouting,
};

use crate::common::{ConstantDcNode, DummyCmdReceiver};

#[test]
fn test_track_bus_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_fx_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Track 2 FX adds +0.5 to its input
    state.handle_command(AudioCommand::SpawnNode(
        track2_fx_id,
        Box::new(ConstantDcNode {
            value: 0.5,
            is_source: false,
        }),
    ));

    // Define Track 1 output node
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    // Define Track 2 input routing to listen to Track 1
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: Some(TrackInputRouting::TrackBus(1)),
            output_node: None,
            output_routing: None,
            first_fx_node: Some(track2_fx_id),
            sends: None,
        },
    )));

    // Set Master Output to Track 2's FX node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(track2_fx_id)));

    // Update Topology to execute Track 1 then Track 2
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![], // No explicit wires, we rely on Track Bus routing!
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(track2_fx_id)],
        ],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Track routing failed to route signals, got {sample}"
        );
    }
}

#[test]
fn test_resample_bus_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_fx_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Track 2 FX just passes input (value is 0)
    state.handle_command(AudioCommand::SpawnNode(
        track2_fx_id,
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
            output_routing: None,
            first_fx_node: None,
            sends: None,
        },
    )));

    // Define Track 2 input routing to listen to Resample Bus
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: Some(TrackInputRouting::ResampleBus),
            output_node: None,
            output_routing: None,
            first_fx_node: Some(track2_fx_id),
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::SetMasterOutput(Some(track2_fx_id)));

    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(track2_fx_id)],
        ],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128];

    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Resample bus routing failed, got {sample}"
        );
    }
}

#[test]
fn test_send_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let return_track_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Return track just passes input
    state.handle_command(AudioCommand::SpawnNode(
        return_track_id,
        Box::new(ConstantDcNode {
            value: 0.0,
            is_source: false,
        }),
    ));

    // Define Track 1 with a send to Return Track
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: Some(vec![tonband::track::SendRouting {
                target_node: return_track_id,
                target_port: "input".into(),
                amount: 0.5,
                post_fx: true,
                post_fader: false,
                gain_node_id: None,
            }]),
        },
    )));

    // Define Return Track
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

    // Update topology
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
            "Send routing failed to route signals, expected 0.5, got {sample}"
        );
    }
}

#[test]
fn test_target_node_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let target_node_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Target node adds +0.5 to its input
    state.handle_command(AudioCommand::SpawnNode(
        target_node_id,
        Box::new(ConstantDcNode {
            value: 0.5,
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

    // Set Master Output to Target Node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(target_node_id)));

    // Update Topology to execute Track 1 then Target Node
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![], // No explicit wires, we rely on TargetNode routing!
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(target_node_id)],
        ],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    state.process(&mut out_buffer, None, &dummy_rx);

    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Target node routing failed, got {sample}"
        );
    }
}

#[test]
fn test_target_node_routing_auto_wires() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let target_node_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Target node adds +0.5 to its input
    state.handle_command(AudioCommand::SpawnNode(
        target_node_id,
        Box::new(ConstantDcNode {
            value: 0.5,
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

    // Set Master Output to Target Node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(target_node_id)));

    // Use GraphScheduler to compute execution order automatically!
    let implicit_wires = state.get_implicit_wires();
    assert_eq!(implicit_wires.len(), 1);
    assert_eq!(implicit_wires[0].output_node, track1_out_id);
    assert_eq!(implicit_wires[0].input_node, target_node_id);

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![track1_out_id, target_node_id];
    scheduler.analyze_graph(&nodes, &implicit_wires);

    println!(
        "DEBUG AUTO WIRES: execution_order = {:?}",
        scheduler.execution_order
    );
    // Update Topology with automatically computed execution order
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![],
        execution_order: scheduler.execution_order.clone(),
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    state.process(&mut out_buffer, None, &dummy_rx);

    // Output should be same as in test_target_node_routing
    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Auto-wired target node routing failed, got {sample}"
        );
    }
}
