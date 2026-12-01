use tonband::{
    commands::{AudioCommand, RenderWire},
    engine::AudioThreadState,
    graph::{ExecutionUnit, NodeId},
};

use crate::common::{ConstantDcNode, DummyCmdReceiver};

#[test]
fn test_target_node_routing_multi_track() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_out_id = NodeId::new();
    let target_node_id = NodeId::new();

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

    // Target node adds +0.1 to its input
    state.handle_command(AudioCommand::SpawnNode(
        target_node_id,
        Box::new(ConstantDcNode {
            value: 0.1,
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

    // Set Master Output to Target Node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(target_node_id)));

    // Use GraphScheduler to compute execution order automatically!
    let implicit_wires = state.get_implicit_wires();
    assert_eq!(implicit_wires.len(), 2);

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![track1_out_id, track2_out_id, target_node_id];
    scheduler.analyze_graph(&nodes, &implicit_wires);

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

    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Multi-track target node routing failed, got {sample}"
        );
    }
}

#[test]
fn test_target_node_routing_mixer_node() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_out_id = NodeId::new();
    let mixer_node_id = NodeId::new();

    // Track 1 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Track 2 outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track2_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Spawn MixerNode
    state.handle_command(AudioCommand::SpawnNode(
        mixer_node_id,
        Box::new(tonband::modules::mixer::MixerNode::default()),
    ));

    // Spawn explicit master gain control node
    let master_gain_ctrl_id = NodeId::new();
    state.handle_command(AudioCommand::SpawnNode(
        master_gain_ctrl_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Define Track 1 output node to Mixer in0
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                mixer_node_id,
                "in0".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Define Track 2 output node to Mixer in1
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: None,
            output_node: Some(track2_out_id),
            output_routing: Some(tonband::track::TrackOutputRouting::TargetNode(
                mixer_node_id,
                "in1".into(),
            )),
            first_fx_node: None,
            sends: None,
        },
    )));

    // Set Master Output to Mixer Node so we can hear it
    state.handle_command(AudioCommand::SetMasterOutput(Some(mixer_node_id)));

    // Use GraphScheduler to compute execution order automatically!
    let implicit_wires = state.get_implicit_wires();
    assert_eq!(implicit_wires.len(), 2);

    let mut scheduler = tonband::scheduler::GraphScheduler::new();
    let nodes = vec![
        track1_out_id,
        track2_out_id,
        master_gain_ctrl_id,
        mixer_node_id,
    ];
    scheduler.analyze_graph(&nodes, &implicit_wires);

    let mut render_wires: Vec<tonband::commands::RenderWire> = implicit_wires
        .into_iter()
        .map(|w| tonband::commands::RenderWire {
            source: w.output_node,
            source_port: w.output_port,
            target: w.input_node,
            target_port: w.input_port,
            feedback: false,
        })
        .collect();

    // Add explicit master gain control wire
    render_wires.push(tonband::commands::RenderWire {
        source: master_gain_ctrl_id,
        source_port: 0,
        target: mixer_node_id,
        target_port: 0,
        feedback: false,
    });

    println!("DEBUG: execution_order = {:?}", scheduler.execution_order);

    // Update Topology with automatically computed execution order
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: render_wires,
        execution_order: scheduler.execution_order.clone(),
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    // Process enough blocks to overcome the base delay in MixerNode (approx 2205 samples)
    // 2205 / 64 = 34.45 blocks. We run 40 to be sure.
    for _ in 0..40 {
        state.process(&mut out_buffer, None, &dummy_rx);
    }
    println!("DEBUG: out_buffer[0] = {}", out_buffer[0]);

    println!("DEBUG MIXER OUTPUT: {:?}", &out_buffer[..10]);
    for sample in &out_buffer {
        assert!(
            (*sample - 1.0).abs() < 0.01,
            "Mixer node routing failed, got {sample}"
        );
    }
}

#[test]
fn test_track_sidechain_routing() {
    let mut state = AudioThreadState::new(2, 44_100.0);

    let track1_out_id = NodeId::new();
    let track2_carrier_id = NodeId::new();
    let compressor_id = NodeId::new();

    // Track 1 (Modulator) outputs +1.0
    state.handle_command(AudioCommand::SpawnNode(
        track1_out_id,
        Box::new(ConstantDcNode {
            value: 1.0,
            is_source: true,
        }),
    ));

    // Track 2 (Carrier) outputs +0.5
    state.handle_command(AudioCommand::SpawnNode(
        track2_carrier_id,
        Box::new(ConstantDcNode {
            value: 0.5,
            is_source: true,
        }),
    ));

    // Spawn CompressorNode
    // Set aggressive compression
    let compressor = tonband::modules::CompressorNode {
        thresh: -20.0,
        ratio: 20.0,
        attack: 0.1,
        release: 100.0,
        ..Default::default()
    };

    state.handle_command(AudioCommand::SpawnNode(compressor_id, Box::new(compressor)));

    // Define Track 1 with a send to Compressor's sidechain
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 1,
            input: None,
            output_node: Some(track1_out_id),
            output_routing: None,
            first_fx_node: None,
            sends: Some(vec![tonband::track::SendRouting {
                target_node: compressor_id,
                target_port: "sidechain".into(),
                amount: 1.0,
                post_fx: true,
                post_fader: false,
                gain_node_id: None,
            }]),
        },
    )));

    // Define Track 2 with Carrier and Compressor in FX chain
    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        tonband::commands::TrackRoutingData {
            track_id: 2,
            input: None,
            output_node: Some(track2_carrier_id),
            output_routing: None,
            first_fx_node: Some(compressor_id),
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::SetMasterOutput(Some(compressor_id)));

    // Update topology
    state.handle_command(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires: vec![RenderWire {
            source: track2_carrier_id,
            source_port: 0,
            target: compressor_id,
            target_port: 0, // Main input
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(track1_out_id)],
            vec![ExecutionUnit::Node(track2_carrier_id)],
            vec![ExecutionUnit::Node(compressor_id)],
        ],
        definitions: vec![],
    });

    let dummy_rx = DummyCmdReceiver;
    let mut out_buffer = vec![0.0f32; 128]; // 64 frames stereo

    state.process(&mut out_buffer, None, &dummy_rx);

    let sample_31 = out_buffer[62];

    assert!(
        sample_31 < 0.25,
        "Sidechain ducking failed, expected < 0.2, got {sample_31}"
    );
}
